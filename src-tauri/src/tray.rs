// 系统托盘图标。
//
// 这个程序平时是「侧边栏常驻 + 主窗口可关」，关掉主窗口后进程还在后台跑。
// 以前没有任何入口能把它彻底关掉，用户只能去任务管理器里杀 —— 所以加一个托盘。
//
// 交互（保持最简）：
//   · 左键点图标  → 显示主窗口（并置前）
//   · 右键菜单    → 显示主窗口 / 显示侧边栏 / 退出

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};

/// 建立托盘。失败只记日志，不影响主功能。
pub fn attach(app: &tauri::AppHandle) {
    let show_main_item = match MenuItem::with_id(app, "show_main", "显示主窗口", true, None::<&str>) {
        Ok(x) => x,
        Err(e) => { eprintln!("[tray] 建菜单项失败: {}", e); return; }
    };
    let toggle_item = match MenuItem::with_id(app, "toggle_sidebar", "显示 / 隐藏侧边栏", true, None::<&str>) {
        Ok(x) => x,
        Err(e) => { eprintln!("[tray] 建菜单项失败: {}", e); return; }
    };
    let quit_item = match MenuItem::with_id(app, "quit", "退出", true, None::<&str>) {
        Ok(x) => x,
        Err(e) => { eprintln!("[tray] 建菜单项失败: {}", e); return; }
    };

    let menu = match Menu::with_items(app, &[&show_main_item, &toggle_item, &quit_item]) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[tray] 创建菜单失败: {}", e);
            return;
        }
    };

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("思源科研工作台")
        .menu(&menu)
        /* 左键不弹菜单，留给「显示主窗口」 */
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "show_main" => show_main(app),
            "toggle_sidebar" => {
                if let Err(e) = crate::sidebar::toggle(app) {
                    eprintln!("[tray] 切换侧边栏失败: {}", e);
                }
            }
            "quit" => {
                /* 退出前把 AppBar 占位撤掉，否则那条屏幕边缘会一直被占着 */
                if let Some(win) = app.get_webview_window(crate::sidebar::LABEL) {
                    crate::appbar::unregister(&win);
                }
                crate::services::stop_all();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            /* 左键单击 → 显示主窗口 */
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle());
            }
        });

    /* 用应用自身的图标，避免再维护一份图片资源 */
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    match builder.build(app) {
        Ok(_) => eprintln!("[tray] 托盘图标已就绪"),
        Err(e) => eprintln!("[tray] 创建托盘失败: {}", e),
    }
}

/// 显示主窗口（被关掉过就重建）
fn show_main(app: &tauri::AppHandle) {
    match app.get_webview_window("main") {
        Some(w) => {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        None => {
            if let Err(e) = crate::sidebar::show_main(app.clone()) {
                eprintln!("[tray] 打开主窗口失败: {}", e);
            }
        }
    }
}
