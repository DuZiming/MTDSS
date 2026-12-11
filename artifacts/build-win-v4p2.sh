#!/usr/bin/env bash
# V4-2 R4i 现场包构建(双 env 烤入纪律:更新链包必带 URL+PUBKEY,产物双串 grep 验证)
set -euo pipefail
cd "$(dirname "$0")/.."

export MTDSS_UPDATE_URL="https://www.mtdss.top/dl/synshu"
export MTDSS_UPDATE_PUBKEY="$(cat keys/update-pub.hex)"
echo "UPDATE_URL=$MTDSS_UPDATE_URL"
echo "PUBKEY=${MTDSS_UPDATE_PUBKEY:0:16}..."

echo "== 1/4 release daemon+cli =="
cargo build --release -p mtdss-cli -p mtdss-daemon

echo "== 2/4 烤入验证(mtdssd.exe 双串) =="
for s in "www.mtdss.top/dl/synshu" "$MTDSS_UPDATE_PUBKEY"; do
  if grep -q "$s" target/release/mtdssd.exe; then echo "OK: $s"; else echo "FAIL: 未烤入 $s"; exit 1; fi
done

echo "== 3/4 tauri build(NSIS) =="
cd ui && npx tauri build 2>&1 | tail -5
cd ..

echo "== 4/4 落位 artifacts + sha256 =="
SRC="ui/src-tauri/target/release/bundle/nsis/Synshu_1.6.0_x64-setup.exe"
DST="artifacts/v4p2-field/Synshu_1.6.0_x64-setup.exe"
test -f "$SRC"
cp -f "$SRC" "$DST"
sha256sum "$DST" | awk '{print $1"  Synshu_1.6.0_x64-setup.exe"}' > "$DST.sha256"
cat "$DST.sha256"
echo "DONE: $DST"
