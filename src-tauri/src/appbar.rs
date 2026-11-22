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
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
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

/// 由「侧边栏窗口矩形」得出占位区矩形。
///
/// **占位区就建在侧边栏自己那块位置上**（用户直觉：侧边栏占住的就是这一块）。
///
/// 【关键】窗口停在这个占位区里时，用普通 set_position 摆进去会被系统推走
/// （实测 1960 → 1367 → 767）；但用「隐藏 → 摆位 → 显示」的**刷新**方式，
/// 窗口就能稳稳待在里面（实测观察 1.5 秒纹丝不动）。
/// 所以这里的几何就是窗口自己，进入方式交给 place_into 处理。
fn occupy_rect(win_rect: Rect) -> Rect {
    win_rect
}

/// `edge` 传 `ABE_RIGHT` 或 `ABE_LEFT`；`rect` 是窗口的物理像素矩形
/// （内部会换算成「内侧的占位区」，见 occupy_rect）。
///
/// ⚠ 换边（左 ↔ 右）时必须先 `ABM_REMOVE` 再 `ABM_NEW`：
/// 一个 hwnd 只能注册一条边，直接 NEW 会失败，表现为
/// 「贴到另一边后其他应用不再让位」。
///
/// ⚠⚠ **这里绝对不能再去 set_position / set_size 窗口。**
/// AppBar 只负责登记占位区，窗口位置完全由吸附逻辑决定。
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

    /* ⚠ 换算成「侧边栏内侧的占位区」，避免与窗口重叠被系统推走 */
    let rect = occupy_rect(rect);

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

        /* 直接把**窗口自己的矩形**登记成占位。
           不调 QUERYPOS —— 它会把本 AppBar 已占的区域也扣掉，
           导致每轮位置漂移。我们只是想「按我现在的位置占住这块」，
           窗口在哪，占位就该在哪。 */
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
    /* 同样的安全闸：异常矩形不登记 */
    if rect.left <= -30000 || rect.top <= -30000
        || rect.right - rect.left < 100
        || rect.bottom - rect.top < 100
    {
        return;
    }
    /* ⚠ 同样要换算成「侧边栏内侧的占位区」 */
    let rect = occupy_rect(rect);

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

    /* 用窗口矩形本身判边，不依赖 current_monitor（贴边跨屏时会判错） */
    let e = edge_from_rect(&win, r);
    register(&win, e, r);
}

/// 让侧边栏「刷新进入」占位区。
///
/// 【为什么需要刷新】
/// 占位区就建在侧边栏自己那块位置上，但用普通 set_position 把窗口摆进去时，
/// 系统会认为「宿主窗口落在了占位区内」，立刻把它推出去（实测：1960 → 1367 → 767）。
///
/// 实测发现：**隐藏窗口 → 摆到目标位置 → 再显示出来**，窗口就能稳稳待在
/// 占位区里（观察 1.5 秒纹丝不动）。因为 ShowWindow 的显示路径不触发那个检查。
///
/// 这就是「刷新进入占位区」：窗口不需要先挪出去再挪回来，
/// 只需要重新显示一次。
/// 原地刷新：hide + show，**位置和尺寸都不动**。
///
/// 实测耗时 8~13ms（人眼基本无法察觉——一帧约 16ms），
/// 比「先把窗口挪到别处再挪回来」那种几十上百毫秒的往返好得多。
///
/// 作用：让系统重新按当前工作区计算一次窗口位置，
/// 把「窗口就在占位区里」这个状态确认下来，防止后面延迟推送。
fn refresh_in_place(win: &WebviewWindow, target: Rect) {
    use raw_window_handle::HasWindowHandle;
    let hwnd = match win.window_handle() {
        Ok(h) => match h.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(w) => w.hwnd.get() as *mut c_void,
            _ => return,
        },
        Err(_) => return,
    };

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(
            hwnd: *mut c_void,
            after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SWP_HIDEWINDOW: u32 = 0x0080;

    let w = (target.right - target.left).max(1);
    let h = (target.bottom - target.top).max(1);

    unsafe {
        /* 隐藏（位置不动） */
        SetWindowPos(hwnd, 0, 0, 0, 0, 0,
                     SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW);
        /* ⚠ 显示时**必须同时指定目标位置**。
           只用 SHOWWINDOW（位置不动）的话，显示那一下系统会按当前工作区
           把窗口摆到占位区外（实测从 0 跳到 600），然后才校正回来。
           把位置和 SHOWWINDOW 写在同一次调用里，就没有中间态了。 */
        SetWindowPos(hwnd, 0, target.left, target.top, w, h,
                     SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// 把侧边栏摆进占位区。
///
/// 【为什么以前要隐藏再显示】
/// 早期占位区建在窗口内侧、且窗口正压在占位区上时，普通 set_position 会被推走，
/// 只能靠「隐藏 → 摆位 → 显示」绕过。
///
/// 【现在不需要隐藏了】
/// 实测：**占位区已经存在**、且窗口不在占位区里时，
/// 直接 SetWindowPos 到目标位置就能稳稳待住（观察 3 秒纹丝不动）。
/// 隐藏会让窗口闪一下（约 60ms），人眼能看见 —— 所以这里彻底不用隐藏。
///
/// 现在的做法就是一次 SetWindowPos 直接摆到位，零闪烁。
fn place_into(win: &WebviewWindow, target: Rect) {
    let _ = win.set_size(tauri::PhysicalSize::new(
        (target.right - target.left).max(1) as u32,
        (target.bottom - target.top).max(1) as u32,
    ));
    let _ = win.set_position(tauri::PhysicalPosition::new(target.left, target.top));
    std::thread::sleep(std::time::Duration::from_millis(30));
}

/// 按「刷新到位 → 建占位区」重建占位区。
///
/// ⚠ 顺序：先把窗口刷新到目标位置，**最后**才登记占位区。
/// 反过来的话，refresh 里的 hide/show 会让系统重算布局，
/// 把刚登记的占位冲掉（实测：窗口到位了，但工作区是满宽）。
pub fn relayout_at(app: &AppHandle, edge: u32, target: Rect) {
    if !is_wanted() {
        return;
    }
    let Some(win) = app.get_webview_window(crate::sidebar::LABEL) else { return };
    if !win.is_visible().unwrap_or(false) {
        return;
    }

    *LAST_RECT.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);

    /* 1) 换边时先撤旧占位（一个 hwnd 只能注册一条边）。
       ⚠ 不能无条件 unregister：启动时占位区已经建好，
       再撤一次会让工作区变回满宽。 */
    let same_edge = { *CUR_EDGE.lock().unwrap_or_else(|e| e.into_inner()) == edge };
    let registered = *REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if registered && !same_edge {
        unregister(&win);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    /* 2) ⚠⚠ **建占位区时窗口必须不在场。**
       实测对比：
         · 窗口在目标位置时建占位区 → 建完约 0.7s 后系统把窗口推走 600px
         · 窗口先移到屏幕外、再建占位区 → 之后摆进来稳如泰山（观察 2 秒无位移）
       系统在 SETPOS 那一刻如果发现宿主窗口压在占位区上，会记一笔，
       稍后再把它推走。窗口不在场就绕过了这一步。 */
    let off = offshore_rect(&win, target);
    let _ = win.set_position(tauri::PhysicalPosition::new(off.left, off.top));
    std::thread::sleep(std::time::Duration::from_millis(40));

    register(&win, edge, target);
    std::thread::sleep(std::time::Duration::from_millis(50));

    /* 3) 摆到目标位置（窗口已在场外，摆进来不会被推） */
    place_into(&win, target);
    std::thread::sleep(std::time::Duration::from_millis(30));

    /* 4) **原地刷新**：hide + show，位置尺寸都不动。
       实测这一下只要 8~13ms（人眼几乎察觉不到，一帧约 16ms），
       作用是让系统重新按当前工作区计算窗口位置 ——
       把「窗口还在占位区里」这个状态彻底确认下来，防止延迟推送。 */
    refresh_in_place(&win, target);

    /* 5) 最后确认一下真的在目标位置；不在就再摆一次 */
    if let Ok(p) = win.outer_position() {
        if (p.x - target.left).abs() > 2 || (p.y - target.top).abs() > 2 {
            let _ = win.set_position(tauri::PhysicalPosition::new(target.left, target.top));
        }
    }
    let _ = app;
}

/// 吸附结束后调用：按**指定的边和矩形**重建占位区。
///
/// 和 relayout_at 走完全相同的流程（换边判断、刷新到位、登记、二次登记），
/// 这里只是给 sidebar 一个语义清晰的名字。
pub fn resync_at(app: &AppHandle, edge: u32, target: Rect) {
    relayout_at(app, edge, target);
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
    if let Ok(Some(mon)) = win.current_monitor() {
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

/// 取一个「屏幕外」的位置，用来临时停放侧边栏。
/// 建占位区之前需要先把它挪开，绕开系统「宿主窗口不能在占位区内」的检查。
fn offshore_rect(win: &WebviewWindow, r: Rect) -> Rect {
    let (ml, mt) = match crate::sidebar::pick_monitor_for(win) {
        Some(m) => {
            let p = m.position();
            (p.x, p.y)
        }
        None => (0, 0),
    };
    Rect {
        left: ml - (r.right - r.left) - 400,
        top: mt,
        right: ml - 400,
        bottom: r.bottom,
    }
}

/// 由「窗口矩形」直接判断它贴的是哪一侧（不依赖 current_monitor）。
///
/// ⚠ 用 current_monitor 的版本（edge_of）在窗口贴边、跨屏边界时会判错，
/// 结果占位区被建到反方向 —— 表现为「侧边栏贴左边，却让右边空出一块」。
/// 这里只比「窗口左沿到屏左」和「窗口右沿到屏右」哪个更小。
fn edge_from_rect(win: &WebviewWindow, r: Rect) -> u32 {
    let (ml, mr) = match crate::sidebar::pick_monitor_for(win) {
        Some(m) => {
            let p = m.position();
            let s = m.size();
            (p.x as i64, p.x as i64 + s.width as i64)
        }
        None => (0, 2560),
    };
    let dist_l = (r.left as i64 - ml).abs();
    let dist_r = (mr - r.right as i64).abs();
    if dist_l <= dist_r { ABE_LEFT } else { ABE_RIGHT }
}

/// 启动时迟到调用：等侧边栏**已经落位**后再建占位区。
///
/// 与 set_enabled 的区别只在于注释里的时序要求：
/// 调用它之前侧边栏必须已经在最终位置（启动流程里我们会先等 2 秒）。
pub fn set_enabled_late(app: &AppHandle, on: bool) -> Result<(), String> {
    set_enabled(app, on);
    Ok(())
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
        /* ⚠ 幂等：已经注册过、且窗口还在同一个位置，就什么都不做。
           重复调用会走一遍「挪开→建占位→摆回」，实测量测期间窗口会闪一下，
           而且第二次调用时窗口已经在占位区外侧，重建会把它推走。 */
        if appbar_is_on() {
            if let (Some(prev), Some(cur)) = (
                *LAST_RECT.lock().unwrap_or_else(|e| e.into_inner()),
                window_rect(&win),
            ) {
                if prev.left == cur.left && prev.top == cur.top
                    && prev.right == cur.right && prev.bottom == cur.bottom
                {
                    return;
                }
            }
        }

        let _ = crate::sidebar::ensure_on_screen(app, &win);
        if let Some(r) = window_rect(&win) {
            /* ⚠ 边由窗口实际贴在哪一侧决定，不能靠 current_monitor
               （窗口贴边时可能跨屏，导致判错边，占位区建到反方向去）。 */
            let e = edge_from_rect(&win, r);
            /* 统一走 relayout_at：刷新到位 → 建占位区。
               不做「挪到屏幕外再摆回来」的往返。 */
            relayout_at(app, e, r);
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

/// 当前是否真的在占位（用户开着 且 已注册）。
pub fn appbar_is_on() -> bool {
    is_wanted() && *REGISTERED.lock().unwrap_or_else(|e| e.into_inner())
}

/// 用户是否开着「占住屏幕边缘」（只看意图，不看是否已注册）。
pub fn is_wanted_pub() -> bool {
    is_wanted()
}

/// 只设置「想占位」的意图，不碰窗口。启动恢复用。
pub fn set_wanted_only(on: bool) {
    set_wanted(on);
}

/// 前端切换开关时调用：写标记文件，供下次启动恢复。
///
/// ⚠ 为什么需要文件：主窗口常常是隐藏的，隐藏窗口里的定时器不一定跑，
/// 光靠前端 invoke 会出现「设置里开着，但重启后别人不让位」。
#[tauri::command]
pub fn appbar_save_flag(app: AppHandle, on: String) -> Result<(), String> {
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("appbar.flag"), if on == "1" { "1" } else { "0" })
        .map_err(|e| e.to_string())
}
