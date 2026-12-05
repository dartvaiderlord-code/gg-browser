use super::*;
use windows::core::{BOOL, PWSTR};

pub(super) fn read(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut ptr = PWSTR::null();
    let result = get(&mut ptr);
    let owned = CoTaskMemPWSTR::from(ptr);
    result?;
    Ok(owned.to_string())
}

pub(super) unsafe fn shortcut(key: u16) -> Option<usize> {
    let down = |k: u16| GetKeyState(k as i32) < 0;
    Some(match key {
        0x4c if down(VK_CONTROL) => FOCUS_ADDRESS,
        0x44 if down(VK_CONTROL) => SAVE_BOOKMARK,
        VK_OEM_COMMA if down(VK_CONTROL) => options::OPTIONS,
        0x54 if down(VK_CONTROL) && down(VK_SHIFT) => REOPEN,
        0x54 if down(VK_CONTROL) => NEW_TAB,
        0x57 if down(VK_CONTROL) => CLOSE_TAB,
        VK_TAB if down(VK_CONTROL) => {
            if down(VK_SHIFT) {
                PREV_TAB
            } else {
                NEXT_TAB
            }
        }
        0x30 | VK_NUMPAD0 if down(VK_CONTROL) => RESET,
        VK_OEM_PLUS | VK_ADD if down(VK_CONTROL) => LARGER,
        VK_OEM_MINUS | VK_SUBTRACT if down(VK_CONTROL) => SMALLER,
        VK_LEFT if down(VK_MENU) => BACK,
        VK_RIGHT if down(VK_MENU) => FORWARD,
        VK_HOME if down(VK_MENU) => BRAND,
        VK_F5 => RELOAD,
        _ => return None,
    })
}

pub(super) unsafe fn install(
    view: &View,
    env: &ICoreWebView2Environment,
    id: u64,
    queue: &Queue,
) -> WinResult<()> {
    let core = &view.core;
    let mut token = 0;
    install_ad_filter(core, env)?;
    let q = queue.clone();
    core.add_DocumentTitleChanged(
        &DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
            q.send(Event::Changed(id));
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_SourceChanged(
        &SourceChangedEventHandler::create(Box::new(move |_, _| {
            q.send(Event::Changed(id));
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_HistoryChanged(
        &HistoryChangedEventHandler::create(Box::new(move |_, _| {
            q.send(Event::Changed(id));
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_, args| {
            if let Some(a) = args {
                let url = read(|p| a.Uri(p))?;
                if url.starts_with("file:") {
                    a.SetCancel(true)?;
                    return Ok(());
                }
            }
            q.send(Event::Loading(id, true));
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            let mut ok = BOOL(0);
            if let Some(a) = args {
                a.IsSuccess(&mut ok)?;
                if !ok.as_bool() {
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                    a.WebErrorStatus(&mut status)?;
                    if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        q.send(Event::Error(
                            id,
                            format!("Ошибка загрузки WebView2 ({})", status.0),
                        ));
                    }
                    return Ok(());
                }
            }
            q.send(Event::Loading(id, false));
            q.send(Event::Changed(id));
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                args.SetHandled(true)?;
                let deferral = args.GetDeferral()?;
                q.send(Event::Popup(Popup { args, deferral }));
            }
            Ok(())
        })),
        &mut token,
    )?;
    let q = queue.clone();
    core.add_WindowCloseRequested(
        &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            q.send(Event::Close(id));
            Ok(())
        })),
        &mut token,
    )?;
    if let Ok(audio) = core.cast::<ICoreWebView2_8>() {
        let q = queue.clone();
        audio.add_IsDocumentPlayingAudioChanged(
            &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |_, _| {
                q.send(Event::AudioChanged(id));
                Ok(())
            })),
            &mut token,
        )?;
    }
    let frame = queue.frame;
    view.controller.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            if let Some(a) = args {
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                let mut key = 0;
                a.KeyEventKind(&mut kind)?;
                a.VirtualKey(&mut key)?;
                if matches!(
                    kind,
                    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                ) && let Some(action) = shortcut(key as u16)
                {
                    a.SetHandled(true)?;
                    PostMessageW(frame, ACTION, action, 0);
                }
            }
            Ok(())
        })),
        &mut token,
    )?;
    if let (Ok(v), Ok(e)) = (
        core.cast::<ICoreWebView2_11>(),
        env.cast::<ICoreWebView2Environment9>(),
    ) {
        let q = queue.clone();
        v.add_ContextMenuRequested(
            &ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    context_menu(&e, &q, &args)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

unsafe fn context_menu(
    env: &ICoreWebView2Environment9,
    queue: &Queue,
    args: &ICoreWebView2ContextMenuRequestedEventArgs,
) -> WinResult<()> {
    let items = args.MenuItems()?;
    let target = args.ContextMenuTarget()?;
    let mut has = BOOL(0);
    target.HasLinkUri(&mut has)?;
    let url = if has.as_bool() {
        read(|p| target.LinkUri(p))
            .ok()
            .and_then(|s| address(&s).ok())
            .map(String::from)
    } else {
        None
    };
    let make = |name: &str| {
        env.CreateContextMenuItem(
            PCWSTR(wide(name).as_ptr()),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )
    };
    let mut count = 0;
    items.Count(&mut count)?;
    let mut copy = None;
    for i in (0..count).rev() {
        let item = items.GetValueAtIndex(i)?;
        let name = read(|p| item.Name(p))?;
        match name.as_str() {
            "copy" => {
                items.RemoveValueAtIndex(i)?;
                copy = Some(item);
            }
            "openLinkInNewTab" | "openLinkInNewWindow" => items.RemoveValueAtIndex(i)?,
            _ => {}
        }
    }
    let copy = match copy {
        Some(c) => c,
        None => {
            let c = make("Копировать")?;
            c.SetIsEnabled(false)?;
            c
        }
    };
    items.InsertValueAtIndex(0, &copy)?;
    for (index, label) in [(1, "Открыть в новой вкладке"), (2, "Открыть в новом окне")]
    {
        let item = make(label)?;
        if let Some(url) = url.clone() {
            let q = queue.clone();
            let mut token = 0;
            item.add_CustomItemSelected(
                &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                    if index == 1 {
                        q.send(Event::NewTab(url.clone()));
                    } else if let Err(e) = std::env::current_exe()
                        .and_then(|exe| std::process::Command::new(exe).arg(&url).spawn())
                    {
                        message(&e.to_string());
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        } else {
            item.SetIsEnabled(false)?;
        }
        items.InsertValueAtIndex(index, &item)?;
    }
    Ok(())
}

unsafe fn install_ad_filter(core: &ICoreWebView2, env: &ICoreWebView2Environment) -> WinResult<()> {
    // Let WebView2 discard unrelated URLs before dispatching to the UI thread.
    let all_sources = core.cast::<ICoreWebView2_22>().ok();
    for host in gg_browser::adblock::hosts() {
        let pattern = wide(&format!("*://*{host}*"));
        if let Some(view) = &all_sources {
            view.AddWebResourceRequestedFilterWithRequestSourceKinds(
                PCWSTR(pattern.as_ptr()),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        } else {
            core.AddWebResourceRequestedFilter(
                PCWSTR(pattern.as_ptr()),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            )?;
        }
    }
    let env = env.clone();
    let mut token = 0;
    core.add_WebResourceRequested(
        &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            if !gg_browser::adblock::ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(());
            }
            if let Some(args) = args {
                let request = args.Request()?;
                let uri = read(|out| request.Uri(out))?;
                if url::Url::parse(&uri).is_ok_and(|url| gg_browser::adblock::blocked(&url)) {
                    let blocked = env.CreateWebResourceResponse(
                        None,
                        403,
                        windows::core::w!("Blocked by GG Browser"),
                        windows::core::w!("Cache-Control: no-store"),
                    )?;
                    args.SetResponse(&blocked)?;
                }
            }
            Ok(())
        })),
        &mut token,
    )
}
