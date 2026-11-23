// 连接 / 密钥 / 路径 这类配置的持久化。
//
// 为什么单独放一个 JSON 文件，而不是继续塞在 localStorage 里：
//
//   localStorage 由 kv-bridge 从 SQLite **异步**填充，页面刚加载时读到的是空对象。
//   更糟的是，主窗口里有两个互相独立的 script 块都调 `cfg()` 读同一个 key
//   （dsh.worktable.learninggraph.v1），各自把「自己关心的字段」整份写回去 ——
//   后写的会把前一个模块刚存的字段覆盖掉。
//   表现就是「退出后 API 地址/令牌没了」。
//
//   改成：这些字段由 Rust 侧读写一个 config.json，
//   启动时同步加载，前端一次拿到全部；保存时按字段 merge（读-改-写），
//   任何一个模块都不会再抹掉别人的字段。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::Manager;

/// 全部需要落盘的配置。
///
/// 只收录「连接 / 密钥 / 路径」这类东西；
/// 展开折叠、象限、看板卡片的 UI 状态仍然走数据库（那些量大且随时在变）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    /* ---------- 本机思源 ---------- */
    pub siyuan_base: String,
    pub siyuan_token: String,
    /// 推送目标：笔记本名 + 文档根路径
    pub push_nb: String,
    pub push_root: String,

    /* ---------- 云端（远程）思源 ---------- */
    pub cloud_base: String,
    pub cloud_token: String,
    /// 云端推送目录（同样按 笔记本 + 根路径）
    pub cloud_nb: String,
    pub cloud_root: String,

    /* ---------- AI ---------- */
    pub ai_base: String,
    pub ai_key: String,
    pub ai_model: String,

    /* ---------- 周报 ---------- */
    /// 周报从哪个思源读数据。空 = 跟本机思源一致。
    pub weekly_api: String,
    /// 周报汇总的文档根路径（连上之后可以改）
    pub weekly_root: String,

    /* ---------- 同步节奏 ---------- */
    /// "auto" 自动 / "manual" 只手动 / "never" 从不同步
    pub sync_mode: String,
    pub sync_auto_push: bool,
    pub sync_auto_pull: bool,
    /// 秒
    pub sync_local_every: u32,
    pub sync_cloud_every: u32,
}

impl Config {
    /// 默认值。用默认值而不是空串，前端第一次打开就有合理配置。
    pub fn with_defaults() -> Self {
        Config {
            siyuan_base: "http://127.0.0.1:6806".into(),
            siyuan_token: "".into(),
            push_nb: "个人".into(),
            push_root: "/日常记录/待办".into(),
            cloud_base: "".into(),
            cloud_token: "".into(),
            cloud_nb: "个人".into(),
            cloud_root: "/日常记录/待办".into(),
            ai_base: "https://api.example.com/v1/chat/completions".into(),
            ai_key: "".into(),
            ai_model: "your-model-name".into(),
            weekly_api: "".into(),
            weekly_root: "/日常记录/待办".into(),
            sync_mode: "auto".into(),
            sync_auto_push: true,
            sync_auto_pull: true,
            sync_local_every: 60,
            /* 云端默认 1 小时：远程请求慢、也容易打扰对方服务器 */
            sync_cloud_every: 3600,
        }
    }

    /// 把空字段补齐成默认值（老配置文件里缺字段时用）
    fn fill_defaults(&mut self) {
        let d = Config::with_defaults();
        if self.siyuan_base.trim().is_empty() { self.siyuan_base = d.siyuan_base; }
        if self.push_nb.trim().is_empty() { self.push_nb = d.push_nb; }
        if self.push_root.trim().is_empty() { self.push_root = d.push_root; }
        if self.cloud_nb.trim().is_empty() { self.cloud_nb = d.cloud_nb; }
        if self.cloud_root.trim().is_empty() { self.cloud_root = d.cloud_root; }
        if self.ai_base.trim().is_empty() { self.ai_base = d.ai_base; }
        if self.ai_model.trim().is_empty() { self.ai_model = d.ai_model; }
        if self.weekly_root.trim().is_empty() { self.weekly_root = d.weekly_root; }
        if self.sync_mode.trim().is_empty() { self.sync_mode = d.sync_mode; }
        if self.sync_local_every == 0 { self.sync_local_every = d.sync_local_every; }
        if self.sync_cloud_every == 0 { self.sync_cloud_every = d.sync_cloud_every; }
    }
}

/// config.json 的路径（应用配置目录下）
pub fn config_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_config_dir().ok()?;
    Some(dir.join("config.json"))
}

/// 读配置。文件不存在 / 解析失败都退回默认值，不让程序起不来。
pub fn load(app: &tauri::AppHandle) -> Config {
    let Some(p) = config_path(app) else {
        return Config::with_defaults();
    };
    let mut c = match std::fs::read_to_string(&p) {
        Ok(txt) => serde_json::from_str::<Config>(&txt).unwrap_or_else(|e| {
            eprintln!("[config] 解析 {} 失败（{}），用默认值", p.display(), e);
            Config::with_defaults()
        }),
        Err(_) => Config::with_defaults(),
    };
    c.fill_defaults();
    c
}

/// 写配置（整份覆盖）。
fn save(app: &tauri::AppHandle, c: &Config) -> Result<(), String> {
    let p = config_path(app).ok_or("拿不到配置目录")?;
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let txt = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
    /* 先写临时文件再改名：避免写一半断电把配置写坏 */
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, txt).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

/// 前端：读全部配置
#[tauri::command]
pub fn config_get(app: tauri::AppHandle) -> Config {
    load(&app)
}

/// 前端：保存配置。
///
/// `patch` 只带要改的字段，其余字段从磁盘上的现值读出来再合并 ——
/// 这样两个设置区块各存各的，不会互相覆盖。
#[tauri::command]
pub fn config_set(app: tauri::AppHandle, patch: serde_json::Value) -> Result<Config, String> {
    let mut cur = load(&app);
    let mut cur_json = serde_json::to_value(&cur).map_err(|e| e.to_string())?;
    if let (Some(dst), Some(src)) = (cur_json.as_object_mut(), patch.as_object()) {
        for (k, v) in src {
            /* 只接受配置里确实存在的字段，避免前端拼错键就多出一个垃圾字段 */
            if dst.contains_key(k) {
                dst.insert(k.clone(), v.clone());
            } else {
                eprintln!("[config] 忽略未知字段：{}", k);
            }
        }
    }
    cur = serde_json::from_value(cur_json).map_err(|e| e.to_string())?;
    cur.fill_defaults();
    save(&app, &cur)?;
    Ok(cur)
}
