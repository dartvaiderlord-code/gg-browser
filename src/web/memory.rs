//! Hidden views can shed caches while retaining navigation and document state.
use super::*;
use std::time::{Duration, Instant};
use windows_sys::core::w;

pub(super) const MEMORY_TIMER: usize = 2;
const IDLE_DELAY: Duration = Duration::from_secs(30);

impl View {
    unsafe fn silent(&self) -> bool {
        let mut audible = windows::core::BOOL(0);
        self.core
            .cast::<ICoreWebView2_8>()
            .and_then(|v| v.IsDocumentPlayingAudio(&mut audible))
            .is_ok()
            && !audible.as_bool()
    }

    pub(super) unsafe fn resume(&self) {
        let mut suspended = windows::core::BOOL(0);
        if let Ok(v) = self.core.cast::<ICoreWebView2_3>()
            && v.IsSuspended(&mut suspended).is_ok()
            && suspended.as_bool()
        {
            let _ = v.Resume();
        }
    }

    unsafe fn suspend(&self, id: u64, queue: Queue) {
        if let Ok(v) = self.core.cast::<ICoreWebView2_3>() {
            let callback =
                TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
                    if result.is_ok() && suspended {
                        queue.send(Event::Suspended(id));
                    }
                    Ok(())
                }));
            let _ = v.TrySuspend(&callback);
        }
    }
}

impl Browser {
    pub(super) unsafe fn background_idle(&mut self, i: usize) {
        self.set_suspend_deadline(i);
        self.arm_memory_timer();
    }

    unsafe fn set_suspend_deadline(&mut self, i: usize) {
        let tab = &mut self.tabs[i];
        tab.suspend_at = (self.ui.settings.suspend_tabs
            && i != self.active
            && tab.status.is_empty()
            && tab.view.as_ref().is_some_and(|v| v.silent()))
        .then(|| Instant::now() + IDLE_DELAY);
    }

    pub(super) unsafe fn arm_memory_timer(&self) {
        let frame = self.ui.frame;
        KillTimer(frame, MEMORY_TIMER);
        if let Some(when) = self.tabs.iter().filter_map(|t| t.suspend_at).min() {
            let ms = when.saturating_duration_since(Instant::now()).as_millis();
            SetTimer(frame, MEMORY_TIMER, (ms + 1) as u32, None);
        }
    }

    pub(super) unsafe fn memory_tick(&mut self) {
        let now = Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if tab.suspend_at.is_some_and(|when| when <= now) {
                tab.suspend_at = None;
                if i != self.active
                    && self.ui.settings.suspend_tabs
                    && tab.status.is_empty()
                    && let Some(v) = tab.view.as_ref()
                    && v.silent()
                {
                    v.suspend(tab.id, self.queue.clone());
                }
            }
        }
        self.arm_memory_timer();
    }

    pub(super) unsafe fn update_memory_policy(&mut self) {
        for i in 0..self.tabs.len() {
            if !self.ui.settings.suspend_tabs
                && let Some(v) = &self.tabs[i].view
            {
                v.resume();
            }
            self.set_suspend_deadline(i);
        }
        self.arm_memory_timer();
    }

    pub(super) unsafe fn suspended(&self, id: u64) {
        // TrySuspend completes asynchronously. A tab can become active while it is pending.
        if let Some((i, tab)) = self.tabs.iter().enumerate().find(|(_, tab)| tab.id == id)
            && (i == self.active || !self.ui.settings.suspend_tabs)
            && let Some(v) = &tab.view
        {
            v.resume();
        }
    }

    pub(super) unsafe fn discard_background(&mut self) {
        let eligible = |i: usize, t: &Tab| {
            i != self.active
                && t.status.is_empty()
                && t.view.as_ref().is_some_and(|v| v.silent())
                && url::Url::parse(&t.url)
                    .ok()
                    .and_then(|u| gg_browser::web_url(u).ok())
                    .is_some()
        };
        if !self.tabs.iter().enumerate().any(|(i, t)| eligible(i, t)) {
            self.feedback("Нет фоновых страниц для выгрузки");
            self.layout();
            return;
        }
        let answer = MessageBoxW(
            self.ui.frame,
            w!(
                "При выборе выгруженные страницы откроются заново. Несохранённые данные на них могут потеряться."
            ),
            w!("Выгрузить фоновые вкладки?"),
            MB_OKCANCEL | MB_ICONQUESTION,
        );
        if answer != IDOK {
            return;
        }
        // Recheck audio after the dialog and ignore queued events from released controllers.
        let mut count = 0;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if eligible(i, tab) {
                self.next += 1;
                tab.id = self.next;
                tab.dormant = true;
                tab.suspend_at = None;
                tab.view = None;
                count += 1;
            }
        }
        self.release_environment();
        self.arm_memory_timer();
        self.feedback(&format!("Выгружено фоновых вкладок — {count}"));
        self.layout();
    }

    pub(super) fn release_environment(&mut self) {
        if self
            .tabs
            .iter()
            .all(|t| t.view.is_none() && t.pending.is_none() && !t.creating)
        {
            self.env = None;
        }
    }
}
