//! Native pointer events for isolated hidden-window diagnostics.
use crate::*;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy)]
pub(crate) enum MouseEvent {
    Down(Point<Pixels>),
    DownCount(Point<Pixels>, usize),
    RightDown(Point<Pixels>),
    Drag(Point<Pixels>),
    Up(Point<Pixels>),
    UpCount(Point<Pixels>, usize),
    RightUp(Point<Pixels>),
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct AppKitPoint {
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
// AppKit's CGPoint consists of two CGFloat values on supported macOS targets.
unsafe impl objc2::encode::Encode for AppKitPoint {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGPoint", &[<f64 as objc2::encode::Encode>::ENCODING; 2]);
}

#[cfg(target_os = "macos")]
pub(crate) fn send(
    window: &Window,
    cx: &mut Context<AppView>,
    events: Vec<MouseEvent>,
) -> Result<()> {
    use objc2::{msg_send, runtime::AnyClass, runtime::AnyObject, sel};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let native_window = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("native diagnostic window handle: {error:?}"))?;
    let RawWindowHandle::AppKit(native) = native_window.as_raw() else {
        anyhow::bail!("native pointer diagnostic requires an AppKit window");
    };
    let view = native.ns_view.as_ptr() as *mut AnyObject;
    let panel: *mut AnyObject = unsafe { msg_send![view, window] };
    ensure!(!panel.is_null(), "native pointer diagnostic has no window");
    let number: isize = unsafe { msg_send![panel, windowNumber] };
    let height = window.viewport_size().height;
    cx.defer(move |_| {
        let event_class = AnyClass::get(c"NSEvent").expect("NSEvent class");
        for (index, event) in events.into_iter().enumerate() {
            let (kind, position, selector, click_count, modifiers) = match event {
                MouseEvent::Down(position) => (1usize, position, sel!(mouseDown:), 1, 0usize),
                MouseEvent::DownCount(position, count) => (1, position, sel!(mouseDown:), count, 0),
                // AppKit's synthetic mouseEventWithType reports buttonNumber 0
                // for RightMouseDown, which GPUI's macOS backend maps to Left.
                // A Ctrl-click is translated by that backend into a real Right
                // press without relying on AppKit's native context-menu path.
                MouseEvent::RightDown(position) => (1, position, sel!(mouseDown:), 1, 1usize << 18),
                MouseEvent::Drag(position) => (6, position, sel!(mouseDragged:), 1, 0),
                MouseEvent::Up(position) => (2, position, sel!(mouseUp:), 1, 0),
                MouseEvent::UpCount(position, count) => (2, position, sel!(mouseUp:), count, 0),
                MouseEvent::RightUp(position) => (2, position, sel!(mouseUp:), 1, 1usize << 18),
            };
            let position = AppKitPoint {
                x: f64::from(f32::from(position.x)),
                y: f64::from(f32::from(height - position.y)),
            };
            let event: *mut AnyObject = unsafe {
                msg_send![event_class,
                    mouseEventWithType: kind,
                    location: position,
                    modifierFlags: modifiers,
                    timestamp: 0f64,
                    windowNumber: number,
                    context: std::ptr::null_mut::<AnyObject>(),
                    eventNumber: 0isize,
                    clickCount: click_count as isize,
                    pressure: 1f32
                ]
            };
            assert!(!event.is_null(), "create native pointer event");
            // Deliver after this GPUI update releases the app borrow.
            unsafe {
                let _: () = msg_send![
                    view, performSelector: selector,
                    withObject: event, afterDelay: (index + 1) as f64 * 0.02
                ];
            }
        }
    });
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn send(_: &Window, _: &mut Context<AppView>, _: Vec<MouseEvent>) -> Result<()> {
    anyhow::bail!("native pointer diagnostic requires macOS");
}
