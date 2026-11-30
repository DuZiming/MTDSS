#!/bin/bash
# r70u Linux x86_64 tar 出包(WSL 原生构建;烤入仅 MTDSS_SIGNALING_URL,更新面 fail-closed 口径)
set -eu
cd /mnt/c/Users/Administrator/Desktop/MTDSS/.claude/worktrees/v4p1
export MTDSS_SIGNALING_URL="https://www.mtdss.top"
export CARGO_TARGET_DIR=/root/t70u-target
# rsproxy 镜像不稳时直连(r22 教训)
if ! timeout 20 curl -sI https://rsproxy.cn -o /dev/null; then
  export CARGO_HOME=/root/.cargo-direct
fi
cargo build --release -p mtdss-cli -p mtdss-daemon 2>&1 | tail -2
ls -la $CARGO_TARGET_DIR/release/mtdss $CARGO_TARGET_DIR/release/mtdssd
# 烤入验证(strings 双二进制各 1 命中)
for b in mtdss mtdssd; do
  echo "== $b =="
  strings $CARGO_TARGET_DIR/release/$b | grep -c "https://www.mtdss.top" || true
done
# 对账字面量(UTF-8 中文)验证 daemon 含 r70s
python3 -c "
data = open('$CARGO_TARGET_DIR/release/mtdssd','rb').read()
print('对账消息在:', '暂存对账:补发布'.encode('utf-8') in data)
" 2>/dev/null || grep -c "$(printf '\xe6\x9a\x82\xe5\xad\x98\xe5\xaf\xb9\xe8\xb4\xa6')" $CARGO_TARGET_DIR/release/mtdssd || true
# 打包(package-tar.sh 有 CRLF 坑:r21b 教训 tr -d '\r')
tr -d '\r' < scripts/package/package-tar.sh > /tmp/pt.sh && chmod +x /tmp/pt.sh
bash /tmp/pt.sh $CARGO_TARGET_DIR/release x86_64-linux /mnt/c/Users/Administrator/Desktop/MTDSS/.claude/worktrees/v4p1/artifacts/v4p1-field-r70u-linux 2>&1 | tail -2
