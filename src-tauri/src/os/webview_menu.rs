use tauri::plugin::TauriPlugin;
use tauri::{Runtime, Webview};

pub const PLUGIN_NAME: &str = "webview-menu";
const INSPECT_ELEMENT_MENU_ITEM: &str = "inspectElement";

pub fn hidden_menu_items(debug: bool) -> &'static [&'static str] {
    if debug {
        return &[];
    }
    &[INSPECT_ELEMENT_MENU_ITEM]
}

pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new(PLUGIN_NAME)
        .on_webview_ready(|webview| {
            hide_menu_items(&webview, hidden_menu_items(cfg!(debug_assertions)))
        })
        .build()
}

#[cfg(any(not(windows), feature = "test-utils"))]
fn hide_menu_items<R: Runtime>(_webview: &Webview<R>, _hidden: &'static [&'static str]) {}

#[cfg(all(windows, not(feature = "test-utils")))]
fn hide_menu_items<R: Runtime>(webview: &Webview<R>, hidden: &'static [&'static str]) {
    if hidden.is_empty() {
        return;
    }
    let _ = webview.with_webview(move |platform_webview| {
        let _ = webview2::filter_context_menu(platform_webview.controller(), hidden);
    });
}

#[cfg(all(windows, not(feature = "test-utils")))]
mod webview2 {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2ContextMenuItemCollection, ICoreWebView2Controller, ICoreWebView2_11,
    };
    use webview2_com::{take_pwstr, ContextMenuRequestedEventHandler};
    use windows::core::{Interface, Result, PWSTR};

    pub fn filter_context_menu(
        controller: ICoreWebView2Controller,
        hidden: &'static [&'static str],
    ) -> Result<()> {
        let core = unsafe { controller.CoreWebView2()? }.cast::<ICoreWebView2_11>()?;
        let handler =
            ContextMenuRequestedEventHandler::create(Box::new(move |_sender, request| {
                let Some(request) = request else {
                    return Ok(());
                };
                remove_menu_items(&unsafe { request.MenuItems()? }, hidden)
            }));
        let mut registration_token = 0;
        unsafe { core.add_ContextMenuRequested(&handler, &mut registration_token) }
    }

    fn remove_menu_items(
        items: &ICoreWebView2ContextMenuItemCollection,
        hidden: &[&str],
    ) -> Result<()> {
        let mut count = 0;
        unsafe { items.Count(&mut count)? };
        for index in (0..count).rev() {
            if hidden.contains(&menu_item_name(items, index)?.as_str()) {
                unsafe { items.RemoveValueAtIndex(index)? };
            }
        }
        Ok(())
    }

    fn menu_item_name(
        items: &ICoreWebView2ContextMenuItemCollection,
        index: u32,
    ) -> Result<String> {
        let item = unsafe { items.GetValueAtIndex(index)? };
        let mut name = PWSTR::null();
        unsafe { item.Name(&mut name)? };
        Ok(take_pwstr(name))
    }
}
