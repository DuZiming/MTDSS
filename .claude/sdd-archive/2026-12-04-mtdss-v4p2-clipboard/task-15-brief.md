### Task 15: 版本 1.6.0 + 冒烟清单

**Files:**
- Modify: `ui/package.json`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/Cargo.toml`(1.5.0→1.6.0;android `app/build.gradle.kts` 与 ios `project.yml` 按 `docs/release-checklist.md` 版本联动口径对齐)
- Create: `docs/smoke-v4p2.md`(镜像 smoke-v4p1.md 结构,验收线 9 项逐条展开成实机步骤:A/B 双 PC 直连+中继各一轮)

- [ ] **Step 1: 四/五处版本文件翻 1.6.0**
- [ ] **Step 2: 写 smoke-v4p2.md**——含验收线 1-9 对应操作与预期、Alt+Shift+V 热键、Explorer 粘贴等待体感记录栏
- [ ] **Step 3: Commit**——`git commit -m "chore(v4p2): 版本 1.6.0 + 冒烟清单 smoke-v4p2"`

