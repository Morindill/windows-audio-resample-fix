use std::cell::RefCell;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn window(cc: &eframe::CreationContext<'_>) -> isize {
    match cc.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

pub fn visible(window: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(window)).as_bool() }
}

pub fn hide(window: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(window), SW_HIDE);
    }
}

pub fn show(window: isize) {
    let hwnd = hwnd(window);
    unsafe {
        let mut rect = RECT::default();
        // A window started in the tray waits off screen; centre it before showing.
        if GetWindowRect(hwnd, &mut rect).is_ok() && rect.right < -10000 {
            let x = (GetSystemMetrics(SM_CXSCREEN) - (rect.right - rect.left)) / 2;
            let y = (GetSystemMetrics(SM_CYSCREEN) - (rect.bottom - rect.top)) / 2;
            let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        }
        let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Returns false after bringing up the window of an instance that is already running.
pub fn single_instance() -> bool {
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\winarf"));
        if mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(other) = FindWindowW(None, w!("WinARF")) {
                show(other.0 as isize);
            }
            return false;
        }
    }
    true
}

#[derive(Clone, Copy)]
pub enum Command {
    ToggleLock,
    Settings,
}

struct Handles {
    tray: TrayIcon,
    lock: CheckMenuItem,
    shown: Option<bool>,
}

thread_local! {
    // Tray handles are not Send; menu events arrive on the thread that created them.
    static HANDLES: RefCell<Option<Handles>> = const { RefCell::new(None) };
}

/// The icon resources embedded by build.rs.
const ICON: u16 = 1;
const ICON_OFF: u16 = 2;

/// Gives the title bar and taskbar the icon drawn for each of their sizes.
pub fn set_window_icon(window: isize) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetrics(metric);
            let resource = PCWSTR(ICON as usize as *const u16);
            if let Ok(icon) = LoadImageW(Some(module.into()), resource, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) {
                SendMessageW(hwnd(window), WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

fn icon(locked: bool) -> Option<Icon> {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) } as u32;
    Icon::from_resource(if locked { ICON } else { ICON_OFF }, Some((size, size))).ok()
}

/// Makes the tray icon, tooltip and menu check mark match the lock state.
pub fn sync(locked: bool) {
    HANDLES.with_borrow_mut(|handles| {
        let Some(handles) = handles else { return };
        handles.lock.set_checked(locked);
        if handles.shown != Some(locked) {
            handles.shown = Some(locked);
            let _ = handles.tray.set_icon(icon(locked));
            let state = if locked { "buffers locked" } else { "not locked" };
            let _ = handles.tray.set_tooltip(Some(format!("WinARF - {state}")));
        }
    });
}

/// Returns false if the tray icon could not be created.
pub fn create(window: isize, ctx: egui::Context, run: impl Fn(Command) + Send + Sync + 'static) -> bool {
    let menu = Menu::new();
    let open = MenuItem::new("Open", true, None);
    let lock = CheckMenuItem::new("Lock buffers", true, false, None);
    let settings = MenuItem::new("Settings", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let separator = PredefinedMenuItem::separator();
    if menu.append_items(&[&open, &lock, &settings, &separator, &quit]).is_err() {
        return false;
    }

    let ids = [open.id().clone(), lock.id().clone(), settings.id().clone(), quit.id().clone()];
    let menu_ctx = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let [open, lock, settings, quit] = &ids;
        if event.id == *open {
            show(window);
        } else if event.id == *lock {
            run(Command::ToggleLock);
        } else if event.id == *settings {
            run(Command::Settings);
            show(window);
        } else if event.id == *quit {
            // Process exit closes every stream, which releases the locks.
            std::process::exit(0);
        }
        menu_ctx.request_repaint();
    })));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            show(window);
            ctx.request_repaint();
        }
    }));

    let mut builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false);
    if let Some(icon) = icon(false) {
        builder = builder.with_icon(icon);
    }
    let Ok(tray) = builder.build() else { return false };
    HANDLES.set(Some(Handles { tray, lock, shown: None }));
    true
}
