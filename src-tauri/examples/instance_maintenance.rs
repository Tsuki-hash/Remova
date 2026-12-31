//! Two real desktop processes, a unique instance identifier and no user vault or windows.
#[path = "../src/instance.rs"]
mod instance;

use std::{
    env,
    process::Command,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
fn main() {
    let child = env::args().nth(1);
    let id = child.clone().unwrap_or_else(|| {
        format!(
            "{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )
    });
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = format!("test.remova.instance.{id}");
    context.config_mut().app.windows.clear();
    let calls = Arc::new(AtomicUsize::new(0));
    let starts = calls.clone();
    let forwards = Arc::new(AtomicUsize::new(0));
    let received = forwards.clone();
    let builder = instance::primary(
        tauri::Builder::default(),
        move || {
            assert!(child.is_none(), "secondary process dispatched maintenance");
            starts.fetch_add(1, Ordering::SeqCst);
        },
        move |_, _, _| {
            received.fetch_add(1, Ordering::SeqCst);
        },
    );
    let app = builder.build(context).unwrap();
    let handle = app.handle().clone();
    let worker = std::thread::spawn(move || {
        let output = Command::new(env::current_exe().unwrap()).arg(id).output();
        handle.exit(0);
        output.unwrap()
    });
    app.run_return(|_, _| {});
    let output = worker.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(forwards.load(Ordering::SeqCst), 1);
    println!("primary maintenance=1, secondary maintenance=0, forwarded=1");
}
