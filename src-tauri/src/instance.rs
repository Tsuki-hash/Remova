pub(crate) fn primary(
    builder: tauri::Builder<tauri::Wry>,
    maintenance: impl FnOnce() + Send + 'static,
    forward: impl FnMut(&tauri::AppHandle, Vec<String>, String) + Sync + Send + 'static,
) -> tauri::Builder<tauri::Wry> {
    // Tauri initializes plugins in registration order. A secondary exits
    // inside single-instance, before any vault maintenance can be scheduled.
    builder
        .plugin(tauri_plugin_single_instance::init(forward))
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("backup-maintenance")
                .setup(move |_, _| {
                    maintenance();
                    Ok(())
                })
                .build(),
        )
}
