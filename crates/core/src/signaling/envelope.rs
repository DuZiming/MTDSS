//! 信令端到端加密信封。
//!
//! 密封 = crypto_box 匿名密封盒（临时密钥，仅接收方能解）；内层载荷带发送方
//! Ed25519 签名（覆盖 body 字节）。接收方解封后用已知发送方公钥验签。
//! 信令服务器只见不透明字节（SignalEnvelope{sender_device_id, sealed}）。

use crate::identity::DeviceIdentity;
use crypto_box::rand_core::OsRng;
use ed25519_dalek::Verifier;
use mtdss_proto::signal::*;
use prost::Message;
use thiserror::Error;

/// 五种信令体（对应 proto 的 BodyProto oneof）。
#[derive(Debug, PartialEq, Clone)]
pub enum SignalBody {
    ConnectRequest {
        session_id: Vec<u8>,
        /// 定向落盘目录（绝对形态；M3c Task 5）。空 = 接收方默认收件目录
        /// （legacy 互通）；非空但非法由接收方 warn 回退默认目录——坏 dir
        /// 不拒收来件，互通语义收口在接收侧。
        target_dir: String,
        /// 任务绑定 id（Task 6/7 的 jobs 注册表接线；空 = legacy）。
        job_id: String,
        /// 任务代表名（V3-1 §6，发起端建卡时按代表名规则算好：单文件本名
        /// /单目录顶层名/多项「首项名 等 N 项」）。接收端会话行/任务行
        /// 非空取之，空（旧端缺省）回退现状——两端同名。服务器不可见
        /// （密封信封内），与 target_dir 同一互通纪律。
        display_name: String,
        /// 冲突策略（skip/overwrite）。刻意不进清单/线协议：清单与其签名
        /// 域保持字节不变，旧端互通。None = 空策略（legacy 等价，线上不
        /// 携带空消息）；接收转换时归一（尾斜杠清理，见
        /// [`TransferPolicySig::from_proto`]）。
        policy: Option<TransferPolicySig>,
        /// 传输作业复用暖连接的请求标记（V3-5 Stage B，proto3 只增不改号
        /// 字段 6）：发起端有可复用直连时置 true；旧端未知字段忽略 → 解出
        /// 缺省 false，按普通新会话处理，互通不破。缺省 false 不编码，
        /// 新端 legacy 形态线上与旧发送端逐字节一致。收发接线在 T3。
        warm_reuse: bool,
        /// 会话定界 nonce（V3-7 票②，proto3 只增不改号字段 7）：发起端每
        /// 握手生成（进程内唯一即可——路由标签非机密、不进持久面），随
        /// 握手带给响应端；响应端的兜底等推凭「本握手 nonce 精确匹配 ∥
        /// 空」过滤分配推送，杜绝同对端多握手并存的推送互偷。旧端未知
        /// 字段忽略 → 解出缺省空串 = 响应端对空不过滤，互通不破；空串
        /// 不编码，legacy 形态线上与旧发送端逐字节一致。
        rendezvous: String,
        /// R6g:源端清单字节合计(接收端匿名卡进度分母托底;0 = 不托,
        /// 旧发送端缺省)。密封信封内,服务器不可见。
        total_bytes: u64,
    },
    ConnectAccept {
        session_id: Vec<u8>,
        /// 同意暖复用的应答标记（V3-5 Stage B，proto3 只增不改号字段 2）：
        /// 接收端有可复用直连时置 true；旧端未知字段忽略 → 解出缺省
        /// false（不复用，照旧新拨），互通不破。收发接线在 T3/T5。
        warm_ok: bool,
    },
    Candidates { session_id: Vec<u8>, addrs: Vec<String> },
    CtrlConnect {
        session_id: Vec<u8>,
        /// 控制通道多流复用协商（V3-5 Stage B，proto3 只增不改号字段 2）：
        /// true = 请求在既有连接上多路复用；旧端未知字段忽略 → 解出缺省
        /// false（照旧新拨），互通不破。收发接线在 T5。
        mux: bool,
        /// 会话定界 nonce（V3-7 票②，proto3 只增不改号字段 3）：ctrl 面
        /// 握手发起方生成携入，响应方据此过滤本握手的分配推送——语义同
        /// ConnectRequest 同名字段。旧端缺省空串 = 不过滤，互通不破。
        rendezvous: String,
    },
    CtrlAccept {
        session_id: Vec<u8>,
        /// 同意控制通道多流复用的应答（V3-5 Stage B，proto3 只增不改号
        /// 字段 2）；旧端解出缺省 false（不复用），互通不破。收发接线在 T5。
        mux: bool,
    },
}

/// 信令面冲突策略（ConnectRequest.policy 的 Rust 形态，与 proto
/// TransferPolicy 一一对应）。不复用 `transport::intake::TransferPolicy`
/// 直接入枚举：信令层与落盘引擎是两个边界，策略的归一（Task 3 评审约束）
/// 必须收口在信令接收转换这一处，引擎只认归一后的条目。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferPolicySig {
    /// 命中即整条跳过（rel 或目录前缀）。
    pub skip: Vec<String>,
    /// 命中即覆盖（rel 或目录前缀）。
    pub overwrite: Vec<String>,
}

impl TransferPolicySig {
    /// proto → 信令策略（接收转换边界）。Task 3 评审约束在此闭合：引擎的
    /// 前缀匹配以「条目 == p 或 rel 以 `p + "/"` 起头」判段边界，条目带
    /// 尾斜杠（`"ab/"`）会让匹配静默落空；策略入系统处统一剥尾斜杠，
    /// 清空后的条目（如 `"/"`、空串）整体丢弃。只清尾不动内部与大小写
    /// （引擎匹配是字节精确比较）。
    fn from_proto(p: &TransferPolicy) -> Self {
        Self {
            skip: normalize_entries(&p.skip),
            overwrite: normalize_entries(&p.overwrite),
        }
    }

    /// 信令策略 → 引擎策略（接收方 RecvCtl 装配）。条目此时已归一。
    pub fn to_engine(&self) -> crate::transport::intake::TransferPolicy {
        crate::transport::intake::TransferPolicy {
            skip: self.skip.clone(),
            overwrite: self.overwrite.clone(),
        }
    }

    /// 引擎策略 → 信令策略（发送方装配 ConnectRequest）。两表皆空 →
    /// None（legacy 等价：空策略与不携带在线上语义一致，不为空表发消息）。
    pub fn from_engine(p: &crate::transport::intake::TransferPolicy) -> Option<Self> {
        if p.skip.is_empty() && p.overwrite.is_empty() {
            return None;
        }
        Some(Self {
            skip: p.skip.clone(),
            overwrite: p.overwrite.clone(),
        })
    }
}

/// 策略条目归一：剥尾部 `/`（可叠多个）后丢弃清空的条目。
fn normalize_entries(list: &[String]) -> Vec<String> {
    list.iter()
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Error)]
pub enum EnvelopeError {
    #[error("decode failed")]
    Decode,
    #[error("cannot open sealed box")]
    Open,
    #[error("sender signature invalid")]
    Signature,
    #[error("payload malformed")]
    Malformed,
}

fn body_to_proto(b: &SignalBody) -> body_proto::Body {
    match b {
        SignalBody::ConnectRequest {
            session_id,
            target_dir,
            job_id,
            display_name,
            policy,
            warm_reuse,
            rendezvous,
            total_bytes,
        } => {
            body_proto::Body::ConnectRequest(ConnectRequest {
                session_id: session_id.clone(),
                target_dir: target_dir.clone(),
                job_id: job_id.clone(),
                policy: policy.as_ref().map(|p| TransferPolicy {
                    skip: p.skip.clone(),
                    overwrite: p.overwrite.clone(),
                }),
                // V3-1 增量:任务代表名随信封下发(空串 proto3 缺省不编码
                // 字段,线上形态与旧发送端逐字节一致)
                display_name: display_name.clone(),
                // V3-5 Stage B:暖复用请求标记(false 缺省不编码,线上形态
                // 与旧发送端逐字节一致——本任务恒 false,收发接线在 T3)
                warm_reuse: *warm_reuse,
                // V3-7 票②:会话定界 nonce(空串缺省不编码,legacy 形态与
                // 旧发送端逐字节一致)
                rendezvous: rendezvous.clone(),
                // R6g:清单合计(0 缺省不编码,旧发送端逐字节一致)
                total_bytes: *total_bytes,
            })
        }
        SignalBody::ConnectAccept { session_id, warm_ok } => {
            body_proto::Body::ConnectAccept(ConnectAccept {
                session_id: session_id.clone(),
                // V3-5 Stage B:暖复用应答标记(false 缺省不编码;本任务恒
                // false,收发接线在 T3/T5)
                warm_ok: *warm_ok,
            })
        }
        SignalBody::Candidates { session_id, addrs } => body_proto::Body::Candidates(Candidates {
            session_id: session_id.clone(),
            addrs: addrs.clone(),
        }),
        SignalBody::CtrlConnect { session_id, mux, rendezvous } => {
            body_proto::Body::CtrlConnect(CtrlConnect {
                session_id: session_id.clone(),
                // V3-5 Stage B:多流复用协商(false 缺省不编码;本任务恒
                // false,收发接线在 T5)
                mux: *mux,
                // V3-7 票②:会话定界 nonce(空串缺省不编码,legacy 形态与
                // 旧发送端逐字节一致)
                rendezvous: rendezvous.clone(),
            })
        }
        SignalBody::CtrlAccept { session_id, mux } => {
            body_proto::Body::CtrlAccept(CtrlAccept {
                session_id: session_id.clone(),
                // V3-5 Stage B:多流复用应答(false 缺省不编码;本任务恒
                // false,收发接线在 T5)
                mux: *mux,
            })
        }
    }
}

fn body_from_proto(b: &body_proto::Body) -> Result<SignalBody, EnvelopeError> {
    Ok(match b {
        body_proto::Body::ConnectRequest(m) => SignalBody::ConnectRequest {
            session_id: m.session_id.clone(),
            // R6g:清单合计(旧端缺省 0 = 不托)
            total_bytes: m.total_bytes,
            // 策略归一收口在接收转换（Task 3 评审约束）：经 open() 进入
            // 系统的策略条目一律无尾斜杠、无空条目
            policy: m.policy.as_ref().map(TransferPolicySig::from_proto),
            target_dir: m.target_dir.clone(),
            job_id: m.job_id.clone(),
            // 任务代表名(V3-1 §6):旧端缺省解出空串,接收端据此回退现状
            display_name: m.display_name.clone(),
            // 暖复用请求标记(V3-5 Stage B):旧端未知字段忽略→缺省 false
            warm_reuse: m.warm_reuse,
            // 会话定界 nonce(V3-7 票②):旧端未知字段忽略→缺省空串,
            // 响应端对空不过滤
            rendezvous: m.rendezvous.clone(),
        },
        body_proto::Body::ConnectAccept(m) => SignalBody::ConnectAccept {
            session_id: m.session_id.clone(),
            // 暖复用应答标记(V3-5 Stage B):旧端缺省 false=不复用
            warm_ok: m.warm_ok,
        },
        body_proto::Body::Candidates(m) => SignalBody::Candidates {
            session_id: m.session_id.clone(),
            addrs: m.addrs.clone(),
        },
        body_proto::Body::CtrlConnect(m) => SignalBody::CtrlConnect {
            session_id: m.session_id.clone(),
            // 多流复用协商(V3-5 Stage B):旧端缺省 false=照旧新拨
            mux: m.mux,
            // 会话定界 nonce(V3-7 票②):旧端缺省空串=不过滤
            rendezvous: m.rendezvous.clone(),
        },
        body_proto::Body::CtrlAccept(m) => SignalBody::CtrlAccept {
            session_id: m.session_id.clone(),
            // 多流复用应答(V3-5 Stage B):旧端缺省 false=不复用
            mux: m.mux,
        },
    })
}

/// Ed25519 公钥 -> X25519 公钥（Montgomery u = (1+y)/(1-y)），
/// 与 x25519_sk 派生的标量在 DH 上自洽：u(A) = x25519(clamp(sk), base)。
fn x25519_pk(pk: &ed25519_dalek::VerifyingKey) -> crypto_box::PublicKey {
    use curve25519_dalek::edwards::CompressedEdwardsY;
    let point = CompressedEdwardsY(*pk.as_bytes())
        .decompress()
        .expect("ed25519 verifying key is a valid curve point");
    crypto_box::PublicKey::from(point.to_montgomery().to_bytes())
}

/// 同一 Ed25519 身份的 X25519 私钥：SHA-512(seed) 前 32 字节，
/// x25519 使用时按标准 clamp（与 Ed25519 签名标量一致，可重复派生）。
fn x25519_sk(me: &DeviceIdentity) -> crypto_box::SecretKey {
    crypto_box::SecretKey::from(me.signing.to_scalar_bytes())
}

/// 密封信令体给接收方：内层 BodyProto 编码字节由发送方 Ed25519 签名，
/// SignalPayload{sig, body} 整体匿名密封，外层 SignalEnvelope 编码返回。
pub fn seal(
    sender: &DeviceIdentity,
    recipient: &ed25519_dalek::VerifyingKey,
    body: &SignalBody,
) -> Vec<u8> {
    let inner = BodyProto { body: Some(body_to_proto(body)) }.encode_to_vec();
    let sig = sender.sign(&inner);
    let payload = SignalPayload { sig: sig.to_bytes().to_vec(), body: inner };
    let sealed = crypto_box::seal(&mut OsRng, &x25519_pk(recipient), &payload.encode_to_vec())
        .expect("crypto_box seal encryption is infallible");
    SignalEnvelope { sender_device_id: sender.device_id.clone(), sealed }.encode_to_vec()
}

/// 解封并验签：以自身身份解密封盒，用发送方公钥验证 sig 覆盖的 body 字节，
/// 再解码出信令体。
pub fn open(
    data: &[u8],
    me: &DeviceIdentity,
    sender_pk: &ed25519_dalek::VerifyingKey,
) -> Result<SignalBody, EnvelopeError> {
    let env = SignalEnvelope::decode(data).map_err(|_| EnvelopeError::Decode)?;
    let plain = crypto_box::seal_open(&x25519_sk(me), &env.sealed).map_err(|_| EnvelopeError::Open)?;
    let payload = SignalPayload::decode(plain.as_slice()).map_err(|_| EnvelopeError::Malformed)?;
    let sig = ed25519_dalek::Signature::from_slice(&payload.sig)
        .map_err(|_| EnvelopeError::Signature)?;
    sender_pk.verify(&payload.body, &sig).map_err(|_| EnvelopeError::Signature)?;
    let inner =
        BodyProto::decode(payload.body.as_slice()).map_err(|_| EnvelopeError::Malformed)?;
    body_from_proto(&inner.body.ok_or(EnvelopeError::Malformed)?)
}
