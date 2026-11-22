//! 把侧边栏注册成 Windows AppBar（像任务栏那样占用一条屏幕边缘）。
//!
//! 注册之后，其他应用「最大化」或「贴边对齐」时会自动避开这块区域，
//! 侧边栏就不会再遮住别人的界面。这是 Windows 官方提供的工作区保留机制
//! （`SHAppBarMessage`），对接的软件很广：资源管理器、Chrome、VS Code、
//! Office 等都支持。
//!
//! 局限（系统限制，不是本程序的 bug）：
//!   · 只对「最大化」和「贴屏幕边缘」的窗口生效
//!   · 普通大小、位置随意的窗口不会自动移开
//!   · 某些全屏游戏/播放器会忽略工作区，仍然覆盖

use std::ffi::c_void;
use std::sync::Mutex;

use tauri::{AppHandle, Manager, WebviewWindow};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarData {
    cb_size: u32,
    hwnd: *mut c_void,
    callback_message: u32,
    edge: u32,
    rect: Rect,
    l_param: isize,
}

const ABM_NEW: u32 = 0x0000_0000;
const ABM_REMOVE: u32 = 0x0000_0001;
const ABM_QUERYPOS: u32 = 0x0000_0002;
const ABM_SETPOS: u32 = 0x0000_0003;
const ABM_SETAUTOHIDEBAR: u32 = 0x0000_0008;

const ABE_LEFT: u32 = 0;
const ABE_TOP: u32 = 1;
const ABE_RIGHT: u32 = 2;
const ABE_BOTTOM: u32 = 3;

#[link(name = "shell32")]
extern "system" {
    fn SHAppBarMessage(dw_message: u32, p_data: *mut AppBarData) -> usize;
}

/// 当前是否已注册（避免重复注册）
static REGISTERED: Mutex<bool> = Mutex::new(false);
/// 用户是否开启了「占住屏幕边缘」（和 REGISTERED 分开：
/// 隐藏侧边栏时会临时撤掉占位，但用户的开关状态不变，
/// 再次呼出时要自动占回来）
static WANTED: Mutex<bool> = Mutex::new(false);
/// 当前注册用的是哪条边（换边时要先 REMOVE 再 NEW）
static CUR_EDGE: Mutex<u32> = Mutex::new(ABE_RIGHT);

/// 当前是否真的在占位（用户开着 且 已注册）。
/// 供 sidebar 决定高度基准：占位时不能用工作区算，否则自我引用。
pub fn appbar_is_on() -> bool {
    is_wanted() && *REGISTERED.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_wanted() -> bool {
    *WANTED.lock().unwrap_or_else(|e| e.into_inner())
}
fn set_wanted(v: bool) {
    *WANTED.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

fn make_data(hwnd: *mut c_void, edge: u32, r: Rect) -> AppBarData {
    AppBarData {
        cb_size: std::mem::size_of::<AppBarData>() as u32,
        hwnd,
        callback_message: 0, // 不接收 ABN_* 回调，够用
        edge,
        rect: r,
        l_param: 0,
    }
}

/// 取得窗口的原始 HWND
fn hwnd_of(win: &WebviewWindow) -> Option<*mut c_void> {
    use raw_window_handle::HasWindowHandle;
    let h = win.window_handle().ok()?;
    match h.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(w) => Some(w.hwnd.get() as *mut c_void),
        _ => None,
    }
}

/// 删除 Windows 标题栏的点击区域（透明窗口常见需求，这里顺带用不到）
fn _unused() {}

/// 把窗口所在的屏幕边缘登记为 AppBar 占位。
///
/// `edge` 传 `ABE_RIGHT` 或 `ABE_LEFT`；`rect` 是窗口的物理像素矩形。
///
/// ⚠ 换边（左 ↔ 右）时必须先 `ABM_REMOVE` 再 `ABM_NEW`：
/// 一个 hwnd 只能注册一条边，直接 NEW 会失败，表现为
/// 「贴到另一边后其他应用不再让位」。
///
/// ⚠⚠ **这里绝对不能再去 set_position / set_size 窗口。**
/// 以前会按 ABM_QUERYPOS 的结果摆窗口，但 QUERYPOS 会把「自己已经
/// 占掉的那条边」也算进扣减里，于是每调一次位置就被推一段：
///   吸附 → register → 窗口被推 → 用户看到的「左右来回跳」
///   开启占位 → 同一套逻辑再跑一遍 → 还是跳
/// 现在改成：**AppBar 只负责登记占位矩形，窗口位置完全由吸附逻辑决定。**

/// 由「窗口矩形」推导出「应该登记为 AppBar 的矩形」。
///
/// ⚠ 踩了很多坑才想清楚的三条约束：
///   1. Windows **不允许 AppBar 自己的窗口停在自己登记的占位区里** ——
///      系统会把窗口强制推出去。所以占位区不能覆盖窗口。这一点很关键：
///      许多“占位后窗口一直被推”的怪现象都来自这里。
///   2. 占位区必须是屏幕最边缘的一条，否则其他应用最大化时不会让位。
///   3. 占位区不能太宽，不然明明是 600px 的侧边栏，却让别的应用空出更大一块。
///
/// 所以这里取**最边缘 1 像素的窄条**：
///   · 贴右 → 占位 = [屏幕右-1, 屏幕右]，是屏幕最右那条细线
///   · 贴左 → 占位 = [屏幕左, 屏幕左+1]
/// 这条细线足够让 Windows 把工作区缩进 1px 之外，
/// 我们又用「窗口自己盖住那条细线」来保证视觉上还是贴着边缘。
///
/// 注意：细条的高度要铺满整个工作区，否则最大化窗口仍会盖住。
fn outside_rect(win: &WebviewWindow, edge: u32, win_rect: Rect) -> Rect {
    let (mon_l, mon_r) = match crate::sidebar::pick_monitor_for(win) {
        Some(m) => {
            let p = m.position();
            let s = m.size();
            (p.x, p.x + s.width as i32)
        }
        None => (win_rect.left, win_rect.right),
    };
    let top = win_rect.top;
    let bottom = win_rect.bottom;
    let n = 1;                       /* 窄条宽度 */

    /* 用 1px 窄条；系统会把窗口挤到窄条外，正好多出 1px。
       让窗口往屏幕内侧多贴 1px 就能抵消（见 sidebar 里的 snap 目标）。 */
    if edge == ABE_RIGHT {
        Rect { left: mon_r - n, top, right: mon_r, bottom }
    } else {
        Rect { left: mon_l, top, right: mon_l + n, bottom }
    }
}

pub fn register(win: &WebviewWindow, edge: u32, rect: Rect) -> bool {
    let Some(hwnd) = hwnd_of(win) else {
        eprintln!("[appbar] 拿不到 HWND，跳过注册");
        return false;
    };

    /* ⚠ 安全闸：矩形必须在某块屏幕内，且尺寸像样。
       窗口还没上屏时 outer_position 会返回哨兵值（-32000 等），
       尺寸也可能是 0。把这种矩形登记成 AppBar，会把整块屏幕外的
       空间「占」下来，窗口随后被钉在屏幕外 —— 看起来就是窗口消失/宽度 0。 */
    if rect.left <= -30000 || rect.top <= -30000
        || rect.right - rect.left < 100
        || rect.bottom - rect.top < 100
    {
        eprintln!(
            "[appbar] 拒绝登记异常矩形 ({}, {})-({}, {})",
            rect.left, rect.top, rect.right, rect.bottom
        );
        return false;
    }

    /* ⚠ 把「窗口矩形」换算成「窗口**外侧**的占位矩形」再登记。
       直接登记窗口矩形会被系统推走（详见 outside_rect 的注释）。 */
    let rect = outside_rect(win, edge, rect);

    /* 已经注册过：如果边没变，只更新位置；变了就整体重来 */
    let was = *REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if was {
        let old_edge = *CUR_EDGE.lock().unwrap_or_else(|e| e.into_inner());
        if old_edge == edge {
            update(win, edge, rect);
            return true;
        }
        unregister(win);
    }

    unsafe {
        let mut d = make_data(hwnd, edge, rect);
        let ok = SHAppBarMessage(ABM_NEW, &mut d);
        if ok == 0 {
            eprintln!("[appbar] ABM_NEW 失败");
            return false;
        }
        *REGISTERED.lock().unwrap_or_else(|e| e.into_inner()) = true;
        *CUR_EDGE.lock().unwrap_or_else(|e| e.into_inner()) = edge;

        /* 登记占位。
           ⚠ 这里刻意**不调 ABM_QUERYPOS**：它会把本 AppBar 已占的区域
           也扣掉，导致位置一轮一轮漂移。
           但也不能直接照搬窗口矩形 —— 如果窗口此刻在屏幕中间，
           会把中间一块登记成占位。调用方（sidebar）负责传一个
           「贴着屏幕边缘的矩形」进来。 */
        let mut s = make_data(hwnd, edge, rect);
        let set_ok = SHAppBarMessage(ABM_SETPOS, &mut s);
        eprintln!(
            "[appbar] 已注册{}侧占位：({}, {})-({}, {}) setpos={}",
            if edge == ABE_RIGHT { "右" } else { "左" },
            rect.left, rect.top, rect.right, rect.bottom, set_ok
        );
        true
    }
}

/// 更新占位区域（窗口被拖动/改尺寸后调用）。
///
/// ⚠ 同样只登记矩形，**不移动窗口**。
pub fn update(win: &WebviewWindow, edge: u32, rect: Rect) {
    if !*REGISTERED.lock().unwrap_or_else(|e| e.into_inner()) {
        return;
    }
    let rect = outside_rect(win, edge, rect);
    /* 同样的安全闸：异常矩形不登记 */
    if rect.left <= -30000 || rect.top <= -30000
        || rect.right - rect.left < 100
        || rect.bottom - rect.top < 100
    {
        return;
    }
    /* 换边不算「更新」，交给 register 走完整流程 */
    let cur_edge = *CUR_EDGE.lock().unwrap_or_else(|e| e.into_inner());
    if cur_edge != edge {
        register(win, edge, rect);
        return;
    }
    let Some(hwnd) = hwnd_of(win) else { return };
    unsafe {
        let mut s = make_data(hwnd, edge, rect);
        SHAppBarMessage(ABM_SETPOS, &mut s);
    }
}

/// 取消占位（隐藏侧边栏、退出时调用）
pub fn unregister(win: &WebviewWindow) {
    let mut g = match REGISTERED.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if !*g {
        return;
    }
    if let Some(hwnd) = hwnd_of(win) {
        unsafe {
            /* 用实际注册时的那条边去移除，否则系统对不上 */
            let e = *CUR_EDGE.lock().unwrap_or_else(|err| err.into_inner());
            let mut d = make_data(hwnd, e, Rect::default());
            SHAppBarMessage(ABM_REMOVE, &mut d);
            /* 顺便关掉自动隐藏标记 */
            let mut h = make_data(hwnd, e, Rect::default());
            SHAppBarMessage(ABM_SETAUTOHIDEBAR, &mut h);
        }
        eprintln!("[appbar] 已取消占位");
    }
    *g = false;
    /* 清掉去抖记录：下次重新登记时不能被误判成「矩形没变」而跳过 */
    *LAST_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// 前端/隐藏时用：只要用户开着「占住屏幕边缘」，就按窗口实际所在的边
/// 重新注册一次。贴到另一边、或从隐藏状态呼出后调用它，占位就能跟上。
///
/// ⚠ 加了「矩形没变就跳过」的判断：吸附动画过程中位置每帧都在变，
/// 如果每一帧都重新 SETPOS，占位区会跟着来回抖，其他应用的工作区
/// 也在跟着变 —— 表现出来就是整屏幕在跳。这里只在**真正落位后**
/// 才更新一次。
pub fn resync(app: &AppHandle) {
    if !is_wanted() {
        return;
    }
    /* ⚠ 吸附动画进行中不要重新登记：
       动画每一帧都在改窗口位置，此时 SETPOS 会让占位区跟着抖，
       工作区一变又反过来触发吸附 —— 形成「一直往另一边移动」。
       等动画结束（SnapGuard drop）后再由调用方 resync 一次即可。 */
    if crate::sidebar::is_snapping() {
        return;
    }
    let Some(win) = app.get_webview_window(crate::sidebar::LABEL) else { return };
    /* 窗口不可见时不要占位 —— 那块空间应该还给其他应用 */
    if !win.is_visible().unwrap_or(false) {
        return;
    }
    let Some(r) = window_rect(&win) else { return };

    /* 和上次登记的矩形一样就什么都不做（防止动画/轮询期间反复 SETPOS） */
    {
        let mut last = LAST_RECT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = *last {
            if prev.left == r.left && prev.top == r.top
                && prev.right == r.right && prev.bottom == r.bottom
                && *REGISTERED.lock().unwrap_or_else(|e| e.into_inner())
            {
                return;
            }
        }
        *last = Some(r);
    }

    let e = edge_of(&win);
    register(&win, e, r);
}

/// 上次登记的占位矩形（用于去抖）
static LAST_RECT: Mutex<Option<Rect>> = Mutex::new(None);

/// 当前窗口的物理矩形
pub fn window_rect(win: &WebviewWindow) -> Option<Rect> {
    let p = win.outer_position().ok()?;
    let s = win.outer_size().ok()?;
    Some(Rect {
        left: p.x,
        top: p.y,
        right: p.x + s.width as i32,
        bottom: p.y + s.height as i32,
    })
}

/// 判断窗口贴的是左边缘还是右边缘（用于决定 AppBar 的 edge）
///
/// ⚠ 不能只看「窗口中心在屏幕中线哪边」——窗口被拖到屏幕中间时
/// 这个判断会在左右之间反复翻转，占位就跟着来回换边，
/// 表现出来就是「开占位后左右跳」。这里改成按**离哪条边更近**算，
/// 并且左右相差不到 5% 时保持上一次的选择（带滞回），避免临界抖动。
pub fn edge_of(win: &WebviewWindow) -> u32 {
    /* ⚠ 用与吸附相同的选屏规则（pick_monitor），不要用 current_monitor：
       窗口贴在屏幕左/右边缘时，有一半可能跨在屏边界上，
       current_monitor 会随机给主屏或副屏，算出来的「离哪边近」也跟着翻，
       占位就会被登记到错误的边/错误的屏上。 */
    let mon = crate::sidebar::pick_monitor_for(win);
    if let Some(mon) = mon {
        let mp = mon.position();
        let ms = mon.size();
        if let Some(r) = window_rect(win) {
            let ml = mp.x as i64;
            let mr = ml + ms.width as i64;
            let dist_l = (r.left as i64 - ml).abs();
            let dist_r = (mr - r.right as i64).abs();
            let span = (mr - ml).max(1);
            let hysteresis = (span as f64 * 0.05) as i64;   /* 5% 死区 */
            if (dist_l - dist_r).abs() <= hysteresis {
                /* 太接近，沿用上一次；没有记录就按右 */
                return *CUR_EDGE_FOR_EDGE.lock().unwrap_or_else(|e| e.into_inner());
            }
            let e = if dist_l <= dist_r { ABE_LEFT } else { ABE_RIGHT };
            *CUR_EDGE_FOR_EDGE.lock().unwrap_or_else(|e| e.into_inner()) = e;
            return e;
        }
    }
    ABE_RIGHT
}

/// edge_of 的滞回记忆（避免临界位置左右翻）
static CUR_EDGE_FOR_EDGE: Mutex<u32> = Mutex::new(ABE_RIGHT);

/// 只设置「用户想要占位」的意图，不做任何窗口操作。
/// 供启动时恢复用：先把意图记下来，等侧边栏显示出来 resync 时再生效。
pub fn set_wanted_only(on: bool) {
    set_wanted(on);
}

/// 给外部（命令）用：注册 / 取消
pub fn set_enabled(app: &AppHandle, on: bool) {
    set_wanted(on);
    let Some(win) = app.get_webview_window(crate::sidebar::LABEL) else { return };
    if on {
        /* ⚠ 只登记，**绝不能移动窗口**。
           开启「占住屏幕边缘」是一个开关行为，用户期望的是
           「我的侧边栏原地不动，只是别的窗口从此会给我让位」，
           而不是「点了开关之后侧边栏自己跑一遍」。
           所以这里：
             1) 先确认窗口在可见范围内（不在才吸回来，这是兜底）
             2) 然后用它当前的真实矩形登记占位
           注意校验「矩形是否安全」交给 register 里的安全闸，
           这里不做任何 set_position / 吸附动画。 */
        let _ = crate::sidebar::ensure_on_screen(app, &win);
        if let Some(r) = window_rect(&win) {
            let e = edge_of(&win);
            register(&win, e, r);
        }
    } else {
        unregister(&win);
    }
}

/// 前端命令：开启 / 关闭「占住屏幕边缘」。
/// 返回当前状态（"on" / "off"），前端据此显示。
#[tauri::command]
pub fn appbar_set(app: AppHandle, on: bool) -> Result<String, String> {
    set_enabled(&app, on);
    Ok(if on { "on".into() } else { "off".into() })
}

/// 前端切换开关时调用：把状态写进标记文件，供下次启动恢复。
#[tauri::command]
pub fn appbar_save_flag(app: AppHandle, on: String) -> Result<(), String> {
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("appbar.flag"), if on == "1" { "1" } else { "0" })
        .map_err(|e| e.to_string())
}
