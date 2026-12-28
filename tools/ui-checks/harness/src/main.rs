//! opens the app's own ember::run() for the ui checks
//! that means the real window and page and commands and engine
//! a thread reads one json command per line and answers with one json line
//!
//! - {"c":"win"} gives the window number and content size and scale
//! - {"c":"prepare","w":1440,"h":900} makes a borderless window of that size in points
//! - {"c":"js","js":"return 1+1"} runs a function body in the page and returns its result
//! - {"c":"quit"} ends the app

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSApplication, NSView, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::WKWebView;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

fn find(view: &NSView) -> Option<Retained<WKWebView>> {
    for v in view.subviews().iter() {
        if let Ok(w) = v.clone().downcast::<WKWebView>() {
            return Some(w);
        }
        if let Some(w) = find(&v) {
            return Some(w);
        }
    }
    None
}

fn target() -> Option<(Retained<NSWindow>, Retained<WKWebView>)> {
    let mtm = MainThreadMarker::new()?;
    for w in NSApplication::sharedApplication(mtm).windows().iter() {
        if let Some(v) = w.contentView() {
            if let Ok(web) = v.clone().downcast::<WKWebView>() {
                return Some((w, web));
            }
            if let Some(web) = find(&v) {
                return Some((w, web));
            }
        }
    }
    None
}

extern "C-unwind" fn yes(_: *mut AnyObject, _: Sel) -> Bool {
    Bool::YES
}

static PREPARED: AtomicBool = AtomicBool::new(false);

fn once(web: &WKWebView) {
    if PREPARED.swap(true, Ordering::Relaxed) {
        return;
    }
    // the page keeps drawing even when another window covers this one
    let s = sel!(_setWindowOcclusionDetectionEnabled:);
    let has: bool = unsafe { msg_send![web, respondsToSelector: s] };
    if has {
        let _: () = unsafe { msg_send![web, _setWindowOcclusionDetectionEnabled: false] };
    }
    let reason = NSString::from_str("checking the interface");
    let info = objc2_foundation::NSProcessInfo::processInfo();
    let token: Retained<AnyObject> = unsafe { msg_send![&*info, beginActivityWithOptions: 0x00FF_FFFF_u64, reason: &*reason] };
    std::mem::forget(token);
}

fn act(c: Value, tx: mpsc::Sender<Value>) {
    let Some((window, web)) = target() else {
        let _ = tx.send(json!({"error": "no window yet"}));
        return;
    };
    once(&web);
    let num = |k: &str| c[k].as_f64().unwrap_or(0.0);
    match c["c"].as_str().unwrap_or("") {
        "win" => {
            let b = web.bounds();
            let _ = tx.send(
                json!({"window": window.windowNumber(), "content": [b.size.width, b.size.height], "scale": window.backingScaleFactor()}),
            );
        }
        "prepare" => {
            // no title bar and no rounded corners but the page itself is untouched
            window.setStyleMask(NSWindowStyleMask::Borderless);
            window.setHasShadow(false);
            window.setIgnoresMouseEvents(true);
            let (w, h) = (num("w"), num("h"));
            let (sx, sy) = window.screen().map_or((0.0, 0.0), |s| {
                let v = s.visibleFrame();
                (v.origin.x + ((v.size.width - w) / 2.0).floor(), v.origin.y + ((v.size.height - h) / 2.0).floor())
            });
            window.setFrame_display(NSRect::new(NSPoint::new(sx, sy), NSSize::new(w, h)), true);
            // an inactive window draws checkboxes and focus in grey
            // so this one claims to be the key window without taking anyone's keyboard
            unsafe {
                let class: *const AnyClass = msg_send![&*window, class];
                let f: extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool = yes;
                let imp: Imp = std::mem::transmute(f);
                for s in [sel!(isKeyWindow), sel!(isMainWindow)] {
                    objc2::ffi::class_replaceMethod(class.cast_mut(), s, imp, c"c@:".as_ptr());
                }
                let center: Retained<AnyObject> = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
                for n in ["NSWindowDidBecomeKeyNotification", "NSWindowDidBecomeMainNotification"] {
                    let n = NSString::from_str(n);
                    let _: () = msg_send![&*center, postNotificationName: &*n, object: &*window];
                }
            }
            window.makeFirstResponder(Some(&web));
            window.orderFrontRegardless();
            let _ = tx.send(json!({"ok": true}));
        }
        "js" => {
            let body = NSString::from_str(&format!(
                "(()=>{{try{{const r=(()=>{{{}}})();return JSON.stringify({{v:r===undefined?null:r}})}}catch(e){{return JSON.stringify({{error:String(e)}})}}}})()",
                c["js"].as_str().unwrap_or("")
            ));
            let done = RcBlock::new(move |v: *mut AnyObject, e: *mut NSError| {
                let out = if let Some(e) = unsafe { e.as_ref() } {
                    json!({"error": e.localizedDescription().to_string()})
                } else if v.is_null() {
                    json!({"v": null})
                } else {
                    let s: Retained<NSString> = unsafe { msg_send![v, description] };
                    serde_json::from_str(&s.to_string()).unwrap_or(json!({"raw": s.to_string()}))
                };
                let _ = tx.send(out);
            });
            unsafe { web.evaluateJavaScript_completionHandler(&body, Some(&done)) };
        }
        "quit" => std::process::exit(0),
        o => {
            let _ = tx.send(json!({"error": format!("unknown command {o}")}));
        }
    }
}

fn ask(c: Value) -> Value {
    let (tx, rx) = mpsc::channel();
    DispatchQueue::main().exec_async(move || act(c, tx));
    rx.recv_timeout(Duration::from_secs(60)).unwrap_or(json!({"error": "timeout"}))
}

fn main() {
    std::thread::spawn(|| {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let c: Value = serde_json::from_str(&line).unwrap_or(json!({}));
            let r = ask(c);
            let mut o = std::io::stdout().lock();
            let _ = writeln!(o, "{r}");
            let _ = o.flush();
        }
        std::process::exit(0);
    });
    ember::run();
}
