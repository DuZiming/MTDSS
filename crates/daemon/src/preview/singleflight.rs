//! 键控单飞(V4-1b T1,建票#4):同键并发请求去重——首调者执行,其余
//! 等待并共享其结果;完成即摘表项(成功失败同面),失败传播给全部等待者
//! 且不缓存——后续请求照常重试。
//!
//! 消费面:thumb 本地生成臂(`thumb_keyed`,键 = `local:{cache_key}`)与
//! loopback 远端转发臂(键 = `remote:{device}:{cache_key}`)——网格突发
//! 同键并发在无单飞下重复 Shell COM 生成/重复 ctrl 往返(台账 T4-M3/
//! T7-M4)。泛用小件,不逐面特化。

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

/// 单飞结果(watch 载荷)。Err 形 = 首调者失败或领导者异常中止(可重试,
/// 不缓存)。
type FlightOut<V> = Result<V, Arc<anyhow::Error>>;

struct FlightSlot<V> {
    /// 结果广播(创建即 None = 在飞;领导者 send 后 Some = 落定)。
    tx: tokio::sync::watch::Sender<Option<FlightOut<V>>>,
}

impl<V: Clone> FlightSlot<V> {
    fn new() -> Self {
        let (tx, _rx) = tokio::sync::watch::channel(None);
        Self { tx }
    }
}

/// 领导者守卫:异常中止(unwind)时兜底——发「领导者中止」错误给等待者
/// + 摘表项(不悬挂不残留);正常完成路径 `sent` 已置,Drop 只摘表项。
struct LeaderGuard<'a, V: Clone, K: Eq + std::hash::Hash + Clone> {
    map: &'a Mutex<HashMap<K, Arc<FlightSlot<V>>>>,
    key: K,
    tx: tokio::sync::watch::Sender<Option<FlightOut<V>>>,
    sent: bool,
}

impl<V: Clone, K: Eq + std::hash::Hash + Clone> Drop for LeaderGuard<'_, V, K> {
    fn drop(&mut self) {
        if !self.sent {
            let _ = self.tx.send(Some(Err(Arc::new(anyhow::anyhow!("单飞领导者异常中止")))));
        }
        self.map.lock().unwrap().remove(&self.key);
    }
}

/// 键控单飞。`run(key, f)`:同键并发收敛为一枚执行;`f` 返回的 future 由
/// 首调者**就地执行**(不经 spawn,借用在途合法),等待者经 watch 共享其
/// 结果(clone 语义,V: Clone);完成即摘表项(成功失败同面)——失败不
/// 缓存,后续请求照常重试;领导者 panic/中止 → 等待者收「中止」错误,
/// 表项照摘。
pub(crate) struct KeyedFlight<K: Eq + std::hash::Hash + Clone, V: Clone> {
    map: Mutex<HashMap<K, Arc<FlightSlot<V>>>>,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> KeyedFlight<K, V> {
    pub(crate) fn new() -> Self {
        Self { map: Mutex::new(HashMap::new()) }
    }

    pub(crate) async fn run<F, Fut>(&self, key: K, f: F) -> FlightOut<V>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = anyhow::Result<V>>,
    {
        let (slot, is_leader) = {
            let mut m = self.map.lock().unwrap();
            match m.entry(key.clone()) {
                std::collections::hash_map::Entry::Vacant(e) => {
                    let s = Arc::new(FlightSlot::new());
                    e.insert(Arc::clone(&s));
                    (s, true)
                }
                std::collections::hash_map::Entry::Occupied(e) => (Arc::clone(e.get()), false),
            }
        };
        if !is_leader {
            // 等待者:订阅后在飞判 None → changed() 等落定(subscribe 即携
            // 当前值,领导者已 send 的迟到加入者直接读 Some,零竞窗)。
            let mut rx = slot.tx.subscribe();
            if let Some(r) = rx.borrow().clone() {
                return r;
            }
            // Err = 发送端 drop(slot Arc 无人持有时理论不可达;兜底面)
            let _ = rx.changed().await;
            return match rx.borrow().clone() {
                Some(r) => r,
                None => Err(Arc::new(anyhow::anyhow!("单飞领导者异常中止"))),
            };
        }
        let mut guard = LeaderGuard { map: &self.map, key, tx: slot.tx.clone(), sent: false };
        let out = f().await.map_err(Arc::new);
        let shared = match &out {
            Ok(v) => Ok(v.clone()),
            Err(e) => Err(Arc::clone(e)),
        };
        let _ = guard.tx.send(Some(shared));
        guard.sent = true;
        drop(guard); // 完成即摘表项(成功失败同;unwind 由 Drop 兜底)
        out
    }

    /// 测试缝:飞行表已空(完成即摘断言面)。
    #[cfg(test)]
    pub(crate) fn map_empty(&self) -> bool {
        self.map.lock().unwrap().is_empty()
    }
}

// ---------- 测试面 ----------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 执行计数器(断言「恰一次执行」)。
    struct Counting {
        calls: AtomicUsize,
    }

    impl Counting {
        fn new() -> Arc<Self> {
            Arc::new(Self { calls: AtomicUsize::new(0) })
        }
        async fn run_once(self: &Arc<Self>, payload: &str) -> anyhow::Result<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await; // 让并发面真实交错
            Ok(format!("{payload}-out"))
        }
    }

    /// 同键 8 路并发:底层执行恰一次,各路收同一结果。
    #[tokio::test]
    async fn same_key_concurrent_runs_once() {
        let flight = Arc::new(KeyedFlight::<String, String>::new());
        let c = Counting::new();
        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let mut futs = Vec::new();
        for _ in 0..8 {
            let b = Arc::clone(&barrier);
            let c = Arc::clone(&c);
            let flight = Arc::clone(&flight);
            futs.push(async move {
                b.wait().await;
                flight.run("k1".into(), || c.run_once("p")).await
            });
        }
        let outs = futures_util::future::join_all(futs).await;
        for o in &outs {
            assert_eq!(o.as_ref().unwrap(), "p-out", "各路同结果");
        }
        assert_eq!(c.calls.load(Ordering::SeqCst), 1, "底层执行恰一次");
    }

    /// 异键并行:互不等待,各自执行。
    #[tokio::test]
    async fn different_keys_run_independently() {
        let flight = Arc::new(KeyedFlight::<String, String>::new());
        let c1 = Counting::new();
        let c2 = Counting::new();
        let (r1, r2) = tokio::join!(
            flight.run("a".into(), || c1.run_once("x")),
            flight.run("b".into(), || c2.run_once("y")),
        );
        assert_eq!(r1.unwrap(), "x-out");
        assert_eq!(r2.unwrap(), "y-out");
        assert_eq!(c1.calls.load(Ordering::SeqCst), 1);
        assert_eq!(c2.calls.load(Ordering::SeqCst), 1);
    }

    /// 同键并发失败:执行收敛恰一次,全部等待者收同一错误;表项摘除,
    /// 下一请求重新执行(失败不缓存)。
    #[tokio::test]
    async fn failure_converges_propagates_and_does_not_cache() {
        let flight = Arc::new(KeyedFlight::<String, String>::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let make = || {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                Err(anyhow::anyhow!("boom"))
            }
        };
        // 首调 + 3 路并发等待者(同键,全部失败)
        let mut futs = Vec::new();
        for _ in 0..4 {
            let mk = make;
            let flight = Arc::clone(&flight);
            futs.push(async move { flight.run("k".into(), mk).await });
        }
        let outs = futures_util::future::join_all(futs).await;
        for o in &outs {
            assert!(o.is_err(), "失败面传播: {o:?}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "失败路径执行亦收敛恰一次");
        // 表项已摘:下一请求重新执行(错误不缓存)
        assert!(flight.map_empty(), "完成即摘表项");
        let again = flight.run("k".into(), make).await;
        assert!(again.is_err(), "失败后仍可重试(再执行)");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "重试 = 新一次执行");
    }

    /// 完成即摘表项:成功路径落定后 map 清空,后续请求照常(经上层缓存
    /// 命中,不在此层)。
    #[tokio::test]
    async fn success_completes_and_clears_table() {
        let flight = Arc::new(KeyedFlight::<String, String>::new());
        let c = Counting::new();
        let r = flight.run("k".into(), || c.run_once("p")).await;
        assert_eq!(r.unwrap(), "p-out");
        assert!(flight.map_empty(), "成功亦摘表项");
    }

    /// 领导者 panic:等待者收「中止」错误,表项摘除(不悬挂)。时序编排:
    /// 领导者先入表(flag1)→ 等待者入表订阅(flag2)→ 领导者见 flag2 再
    /// 炸——保证等待者真正 join 在飞领导者,而非迟到自 лидер。
    #[tokio::test]
    async fn leader_panic_does_not_hang_joiners() {
        let flight = Arc::new(KeyedFlight::<String, String>::new());
        let key = "panic-key".to_string();
        let leader_entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let joiner_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let leader = {
            let flight = Arc::clone(&flight);
            let k = key.clone();
            let leader_entered = Arc::clone(&leader_entered);
            let joiner_ready = Arc::clone(&joiner_ready);
            async move {
                flight
                    .run(k, || async {
                        leader_entered.store(true, std::sync::atomic::Ordering::SeqCst);
                        while !joiner_ready.load(std::sync::atomic::Ordering::SeqCst) {
                            tokio::task::yield_now().await;
                        }
                        panic!("领导者爆炸");
                        #[allow(unreachable_code)]
                        Err::<String, _>(anyhow::anyhow!("unreachable"))
                    })
                    .await
            }
        };
        let joiner = {
            let flight = Arc::clone(&flight);
            let k = key.clone();
            let leader_entered = Arc::clone(&leader_entered);
            let joiner_ready = Arc::clone(&joiner_ready);
            async move {
                // 等领导者入表(在飞 slot 在场)再 join
                while !leader_entered.load(std::sync::atomic::Ordering::SeqCst) {
                    tokio::task::yield_now().await;
                }
                joiner_ready.store(true, std::sync::atomic::Ordering::SeqCst);
                flight.run(k, || async { Ok("never".to_string()) }).await
            }
        };
        let (lr, jr) = tokio::join!(async { tokio::spawn(leader).await }, joiner);
        // 领导者任务 panic → JoinErr
        assert!(lr.is_err(), "领导者 panic 如实上抛");
        // 等待者收「中止」错误(不悬挂、不误收他人结果)
        assert!(jr.is_err(), "等待者收中止错误而非悬挂: {jr:?}");
        assert!(
            format!("{jr:?}").contains("单飞领导者异常中止"),
            "中止错误词面: {jr:?}"
        );
        assert!(flight.map_empty(), "panic 亦摘表项");
    }
}
