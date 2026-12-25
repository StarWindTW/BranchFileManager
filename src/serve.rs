//! The window's side of the MCP bridge: it answers what the tools ask.
use super::*;
use crate::{
    bridge::{Answer, Ask, Bridge, Job},
    guide, tools,
};
use std::sync::{Arc, Mutex, mpsc};

impl Manager {
    pub fn app_state(&self) -> tools::State {
        let loaded = !self.root.path.as_os_str().is_empty();
        let folder = loaded.then(|| self.root.get(&self.folder_key));
        let visible = folder
            .and_then(|f| {
                let children = f.children.as_ref()?;
                let start = (f.page * f.page_size).min(children.len());
                let end = (start + f.page_size).min(children.len());
                Some(
                    children[start..end]
                        .iter()
                        .take(60)
                        .map(Node::name)
                        .collect(),
                )
            })
            .unwrap_or_default();
        tools::State {
            root: loaded.then(|| self.root.path.clone()),
            folder: folder.map(|f| f.path.clone()),
            selected: (loaded && !self.selected.is_empty())
                .then(|| self.root.get(&self.selected).path.clone()),
            page: match self.page {
                Page::Files => "files",
                Page::Home => "home",
                Page::Agents => "agents",
                Page::Settings => "settings",
            },
            direction: match self.direction {
                Direction::Left => "left",
                Direction::Right => "right",
                Direction::Around => "around",
            },
            scheme: self.scheme.id(),
            dark: self.dark,
            visible,
        }
    }
    fn answer(&mut self, ask: Ask, w: &Window, cx: &mut Context<Self>) -> Result<Answer, String> {
        match ask {
            Ask::State => Ok(Answer::State(self.app_state())),
            Ask::Seen { tool, client } => {
                self.last_request = Some(guide::LastRequest {
                    at: std::time::SystemTime::now(),
                    tool,
                    client: client.map(|c| {
                        c.chars()
                            .filter(|c| !c.is_control())
                            .take(60)
                            .collect::<String>()
                    }),
                });
                cx.notify();
                Ok(Answer::Done)
            }
            Ask::Reveal(path) => {
                if self.root.path.as_os_str().is_empty() {
                    return Err("no folder is open in Branchfile".into());
                }
                let shown = self.show_path(&path, w, cx);
                cx.notify();
                shown.map(|()| Answer::Done).map_err(|e| e.to_string())
            }
        }
    }
    /// Starts the loopback bridge and answers its questions on the window thread.
    pub fn listen(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Ok(dir) = workspace::state_dir() else {
            return;
        };
        let (bridge, jobs) = match Bridge::start(&dir) {
            Ok(started) => started,
            Err(e) => {
                eprintln!("MCP 橋接無法啟動 {e}");
                return;
            }
        };
        self.bridge = Some(bridge);
        let jobs: Arc<Mutex<mpsc::Receiver<Job>>> = Arc::new(Mutex::new(jobs));
        cx.spawn_in(w, async move |this, cx| {
            loop {
                // Sleeps on a worker thread until a request arrives: no polling.
                let queue = jobs.clone();
                let job = cx
                    .background_executor()
                    .spawn(async move { queue.lock().ok()?.recv().ok() })
                    .await;
                let Some(job) = job else { return };
                let outcome = this.update_in(cx, |this, w, cx| this.answer(job.ask, w, cx));
                let _ = job
                    .reply
                    .send(outcome.unwrap_or_else(|_| Err("the window is closing".into())));
            }
        })
        .detach();
    }
}
