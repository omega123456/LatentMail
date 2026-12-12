use latentmail_lib::os::webview_menu::{hidden_menu_items, plugin, PLUGIN_NAME};
use tauri::plugin::Plugin;

#[test]
fn hides_the_inspect_item_from_the_native_menu_in_release_builds() {
    assert_eq!(hidden_menu_items(false), ["inspectElement"]);
}

#[test]
fn keeps_the_inspect_item_in_debug_builds() {
    assert!(hidden_menu_items(true).is_empty());
}

#[test]
fn builds_the_plugin_the_app_registers() {
    assert_eq!(plugin::<tauri::Wry>().name(), PLUGIN_NAME);
}

#[test]
fn runs_its_hook_when_a_webview_opens() {
    let application = tauri::test::mock_builder()
        .plugin(plugin())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();

    let window = tauri::WebviewWindowBuilder::new(&application, "main", Default::default())
        .visible(false)
        .build();

    assert!(window.is_ok());
}
