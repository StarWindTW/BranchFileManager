//! "Connect your AI agent": the prompt and settings the user copies, the
//! section at the top of the Agents page and the card on the home page.
//! Nothing here reads or writes any agent's settings, and nothing here sees
//! the bridge token.
use super::*;
use serde_json::json;
use std::time::{Duration, SystemTime};

/// The name agents know the server by.
const SERVER: &str = "branchfile";

/// Sentences to try once an agent is connected.
const EXAMPLES: [(&str, &str); 4] = [
    ("example-excel", "幫我找上週修改的 Excel"),
    (
        "example-name",
        "找檔名有「預算」的檔案，並在 Branchfile 顯示給我看",
    ),
    ("example-recent", "最近 24 小時我改過哪些檔案？"),
    ("example-large", "找出最大的三個影片檔"),
];

/// The request an agent made last, kept in memory only.
pub struct LastRequest {
    pub at: SystemTime,
    pub tool: String,
    /// The name the MCP client gave itself.
    pub client: Option<String>,
}

/// The program an agent has to start: this one.
pub fn exe_path() -> String {
    let path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Branchfile.exe".into());
    match path.strip_prefix(r"\\?\") {
        Some(plain) if !plain.starts_with("UNC\\") => plain.to_owned(),
        _ => path,
    }
}

/// A string as JSON writes it, which is also a valid TOML basic string.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// One argument for PowerShell, cmd or a Unix shell.
fn shell(path: &str, windows: bool) -> String {
    if !windows {
        format!("'{}'", path.replace('\'', r"'\''"))
    } else if path.contains(['$', '`', '“', '”', '„']) {
        // PowerShell would expand these inside double quotes.
        let mut out = String::from("'");
        for c in path.chars() {
            if matches!(c, '\'' | '‘' | '’') {
                out.push(c);
            }
            out.push(c);
        }
        out.push('\'');
        out
    } else {
        format!("\"{path}\"")
    }
}

/// The `--` is quoted: PowerShell drops a bare one on the way to `claude`.
fn claude_command(exe: &str) -> String {
    format!(
        "claude mcp add --scope user {SERVER} \"--\" {} --mcp",
        shell(exe, cfg!(windows))
    )
}

fn codex_toml(exe: &str) -> String {
    format!(
        "[mcp_servers.{SERVER}]\ncommand = {}\nargs = [\"--mcp\"]",
        quoted(exe)
    )
}

fn pretty(value: serde_json::Value) -> String {
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Claude Desktop, Cursor and Gemini CLI.
fn servers_json(exe: &str) -> String {
    pretty(json!({ "mcpServers": { SERVER: { "command": exe, "args": ["--mcp"] } } }))
}

fn omp_json(exe: &str) -> String {
    pretty(
        json!({ "mcpServers": { SERVER: { "type": "stdio", "command": exe, "args": ["--mcp"] } } }),
    )
}

fn opencode_json(exe: &str) -> String {
    pretty(
        json!({ "mcp": { SERVER: { "type": "local", "command": [exe, "--mcp"], "enabled": true } } }),
    )
}

pub struct Setup {
    pub id: &'static str,
    pub name: &'static str,
    pub place: &'static str,
    pub code: String,
}

pub fn setups(exe: &str) -> [Setup; 6] {
    let setup = |id, name, place, code| Setup {
        id,
        name,
        place,
        code,
    };
    [
        setup(
            "setup-claude",
            "Claude Code",
            "在終端機執行這一行指令。",
            claude_command(exe),
        ),
        setup(
            "setup-codex",
            "Codex",
            "加到 ~/.codex/config.toml。",
            codex_toml(exe),
        ),
        setup(
            "setup-gemini",
            "Gemini CLI",
            "併入 ~/.gemini/settings.json，保留原有的其他項目。",
            servers_json(exe),
        ),
        setup(
            "setup-omp",
            "OMP",
            "併入 ~/.omp/agent/mcp.json，保留原有的其他項目。",
            omp_json(exe),
        ),
        setup(
            "setup-opencode",
            "OpenCode",
            "併入 ~/.config/opencode/opencode.jsonc，保留原有的其他項目。",
            opencode_json(exe),
        ),
        setup(
            "setup-json",
            "其他（Claude Desktop、Cursor）",
            "併入該程式的 MCP 設定檔（mcpServers），保留原有的其他項目。",
            servers_json(exe),
        ),
    ]
}

/// What the user pastes into any agent. It has to make sense on its own.
pub fn prompt(exe: &str) -> String {
    format!(
        "請幫我把 Branchfile 接成你的 MCP 伺服器，讓你能幫我找檔案，並在 Branchfile 視窗裡指給我看。

伺服器名稱：{SERVER}
傳輸方式：stdio
執行檔：{exe}
參數：--mcp

請照這些步驟做：
1. 加到你自己的「使用者層級」MCP 設定，不要只加到某個專案。
2. 修改前先備份那個設定檔。
3. 只新增 {SERVER} 這一項，其他設定一律不要改。設定檔裡可能有金鑰，不要把其他內容顯示出來。如果已經有 {SERVER}，只更新它的執行檔路徑和參數。
4. 依你使用的格式寫入（路徑的跳脫已經處理好）：

Claude Code（指令）：
{claude}

Codex（config.toml）：
{codex}

OpenCode（opencode.jsonc）：
{opencode}

OMP（mcp.json）：
{omp}

Gemini CLI、Claude Desktop、Cursor 和其他用戶端（JSON）：
{servers}

5. 告訴我是否需要重新啟動你才會生效。
6. 生效後呼叫 {SERVER} 的 get_app_state 工具確認連線，把結果告訴我。如果它回報 Branchfile 尚未執行，代表連線本身是正常的。

這個伺服器只能依檔名、路徑、大小和時間尋找並顯示檔案，不能讀取檔案內容，也不能搬移、刪除或執行任何東西。",
        claude = claude_command(exe),
        codex = codex_toml(exe),
        opencode = opencode_json(exe),
        omp = omp_json(exe),
        servers = servers_json(exe),
    )
}

/// `2026-12-25 16:47:45`, in UTC+8 like every time the app shows.
fn readable(at: SystemTime) -> String {
    let time = finder::format_time(at);
    time.get(..19).unwrap_or(&time).replace('T', " ")
}

/// A rounded box in the look of the settings page.
fn card(p: &reader::Palette) -> Div {
    div()
        .p_5()
        .rounded(px(16.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.surface))
        .flex()
        .flex_col()
        .gap_3()
        .min_w_0()
}

/// Text to copy. Long lines wrap inside the box.
fn code_box(p: &reader::Palette, text: String) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_3()
        .rounded_lg()
        .bg(rgb(p.control))
        .text_size(px(12.))
        .font_family(if cfg!(windows) {
            "Consolas"
        } else {
            "monospace"
        })
        .child(text)
}

fn heading(text: &'static str) -> Div {
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

impl Manager {
    fn copy(&mut self, id: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let delay = cx.background_executor().timer(Duration::from_secs(2));
        let reset = cx.spawn(async move |this, cx| {
            delay.await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((id, reset));
        cx.notify();
    }

    fn copy_button(
        &self,
        id: &'static str,
        label: &'static str,
        text: String,
        main: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = reader::palette(self.dark);
        let done = self.copied.as_ref().is_some_and(|(c, _)| *c == id);
        div()
            .id(id)
            .flex_shrink_0()
            .cursor_pointer()
            .px_4()
            .py_2()
            .rounded_lg()
            .bg(rgb(if done {
                0x15803d
            } else if main {
                ACCENT
            } else {
                p.control
            }))
            .text_color(rgb(if done || main { 0xffffff } else { p.ink }))
            .hover(move |s| {
                s.bg(rgb(if done {
                    0x15803d
                } else if main {
                    0x1d4ed8
                } else {
                    p.hover_bg
                }))
            })
            .child(if done { "已複製" } else { label })
            .on_click(cx.listener(move |this, _, _, cx| this.copy(id, text.clone(), cx)))
    }

    /// Whether agents can reach this window, and who asked last.
    fn agent_status(&self) -> Div {
        let p = reader::palette(self.dark);
        let (dot, state) = match &self.bridge {
            Some(bridge) if bridge.current() => (0x16a34a, "這個視窗已準備好接收 Agent 的請求"),
            Some(_) => (
                0xd97706,
                "目前由另一個 Branchfile 視窗接收 Agent 的請求；要改用這個視窗，請關閉所有視窗後重新開啟",
            ),
            None => (
                0xdc2626,
                "這個視窗無法接收 Agent 的請求，請重新啟動 Branchfile",
            ),
        };
        let last = match &self.last_request {
            Some(last) => format!(
                "最近一次 Agent 請求：{}　·　{}{}",
                readable(last.at),
                last.tool,
                last.client
                    .as_ref()
                    .map(|c| format!("　·　{c}"))
                    .unwrap_or_default()
            ),
            None => "還沒有 Agent 連線過".into(),
        };
        let mut status = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(10.))
                            .rounded_full()
                            .bg(rgb(dot)),
                    )
                    .child(div().flex_1().min_w_0().child(state)),
            )
            .child(div().text_color(rgb(p.gray)).child(last));
        if self.root.path.as_os_str().is_empty() {
            status = status.child(
                div()
                    .text_color(rgb(p.gray))
                    .child("目前沒有開啟工作區。要 Agent 找檔案，請先在首頁開啟一個。"),
            );
        }
        status
    }

    pub fn connect_section(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let exe = exe_path();
        let prompt = prompt(&exe);
        let explain = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_color(rgb(p.gray))
            .child(
                "Agent 會自己啟動 Branchfile.exe --mcp，你不需要手動開任何伺服器；它只在這台電腦上和這個視窗溝通。",
            )
            .child(
                "它能尋找並顯示檔案（找到的檔名與路徑會交給你的 Agent），不能讀取檔案內容、搬移、刪除或執行任何東西。",
            );
        let main = card(&p)
            .child(heading("連接 AI Agent"))
            .child(explain)
            .child(self.agent_status())
            .child(div().flex().child(self.copy_button(
                "copy-prompt",
                "複製提示詞給 Agent",
                prompt.clone(),
                true,
                cx,
            )))
            .child(
                div()
                    .text_color(rgb(p.gray))
                    .child("貼給任何一個 AI Agent，讓它自己完成設定。複製的內容如下："),
            )
            .child(code_box(&p, prompt));
        let mut examples = card(&p).child(heading("說說看")).child(
            div()
                .text_color(rgb(p.gray))
                .child("接好之後，直接對 Agent 說："),
        );
        for (id, sentence) in EXAMPLES {
            examples = examples.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(format!("「{sentence}」")))
                    .child(self.copy_button(id, "複製", sentence.into(), false, cx)),
            );
        }
        let mut manual = card(&p).child(heading("自己設定")).child(
            div()
                .text_color(rgb(p.gray))
                .child("想自己動手時，選你用的 Agent。本程式不會修改任何 Agent 的設定檔。"),
        );
        for setup in setups(&exe) {
            manual = manual.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .child(div().font_weight(FontWeight::BOLD).child(setup.name))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(p.gray))
                                            .child(setup.place),
                                    ),
                            )
                            .child(self.copy_button(
                                setup.id,
                                "複製",
                                setup.code.clone(),
                                false,
                                cx,
                            )),
                    )
                    .child(code_box(&p, setup.code)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .min_w_0()
            .child(main)
            .child(examples)
            .child(manual)
    }

    /// Three steps for a new user, until dismissed.
    pub fn guide_card(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let mut steps = div().flex().flex_wrap().gap_3();
        for (number, title, note) in [
            ("1", "建立工作區", "選一個要找檔案的資料夾"),
            ("2", "連接 AI Agent", "複製提示詞貼給你的 Agent"),
            ("3", "直接說要找什麼", "例如「幫我找上週修改的 Excel」"),
        ] {
            steps = steps.child(
                div()
                    .flex_1()
                    .min_w(px(170.))
                    .flex()
                    .gap_3()
                    .p_3()
                    .rounded_xl()
                    .bg(rgb(p.control))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(24.))
                            .rounded_full()
                            .bg(rgb(ACCENT))
                            .text_color(rgb(0xffffff))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(number),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::BOLD).child(title))
                            .child(div().text_size(px(12.)).text_color(rgb(p.gray)).child(note)),
                    ),
            );
        }
        card(&p)
            .mt_4()
            .child(heading("開始使用"))
            .child(steps)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("guide-connect")
                            .cursor_pointer()
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(ACCENT))
                            .hover(|s| s.bg(rgb(0x1d4ed8)))
                            .text_color(rgb(0xffffff))
                            .child("連接 AI Agent")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.navigate(home::Page::Agents, cx)),
                            ),
                    )
                    .child(
                        div()
                            .id("guide-dismiss")
                            .cursor_pointer()
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .text_color(rgb(p.gray))
                            .hover(move |s| s.bg(rgb(p.hover_bg)))
                            .child("知道了，不再顯示")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.guide = false;
                                if let Err(e) = workspace::dismiss_guide() {
                                    this.message = format!("無法儲存設定 · {e}");
                                }
                                cx.notify();
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const PATHS: [&str; 4] = [
        r"C:\Users\a b\AppData\Local\Programs\Branchfile\Branchfile.exe",
        r"D:\工具 箱\檔案 分支\Branchfile.exe",
        r"\\server\share\it's $here\Branchfile.exe",
        "/home/使用者/my apps/branchfile",
    ];

    fn blocks(text: &str) -> Vec<Value> {
        let mut found = vec![];
        let mut rest = text;
        while let Some(at) = rest.find("\n{\n") {
            rest = &rest[at + 1..];
            let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
            found.push(stream.next().unwrap().unwrap());
            rest = &rest[stream.byte_offset()..];
        }
        found
    }

    #[::core::prelude::v1::test]
    fn every_json_setting_parses_back_to_the_real_path() {
        for path in PATHS {
            let all = setups(path);
            for i in [2, 3, 5] {
                let v: Value = serde_json::from_str(&all[i].code).unwrap();
                assert_eq!(v["mcpServers"][SERVER]["command"], path);
                assert_eq!(v["mcpServers"][SERVER]["args"], json!(["--mcp"]));
            }
            assert_eq!(
                serde_json::from_str::<Value>(&all[3].code).unwrap()["mcpServers"][SERVER]["type"],
                "stdio"
            );
            let v: Value = serde_json::from_str(&all[4].code).unwrap();
            assert_eq!(v["mcp"][SERVER]["command"], json!([path, "--mcp"]));
            assert_eq!(v["mcp"][SERVER]["type"], "local");
            assert_eq!(v["mcp"][SERVER]["enabled"], true);
        }
    }

    #[::core::prelude::v1::test]
    fn the_toml_string_and_the_commands_are_escaped() {
        assert_eq!(
            codex_toml(r"D:\工具 箱\Branchfile.exe"),
            "[mcp_servers.branchfile]\ncommand = \"D:\\\\工具 箱\\\\Branchfile.exe\"\nargs = [\"--mcp\"]"
        );
        assert_eq!(shell(r"C:\a b\x.exe", true), r#""C:\a b\x.exe""#);
        assert_eq!(shell(r"C:\it's $x\x.exe", true), r"'C:\it''s $x\x.exe'");
        assert_eq!(shell("/a b/it's", false), r"'/a b/it'\''s'");
        assert!(claude_command("x").starts_with("claude mcp add --scope user branchfile \"--\" "));
    }

    #[::core::prelude::v1::test]
    fn the_request_time_is_easy_to_read() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(3_600);
        assert_eq!(readable(at), "1970-01-01 09:00:00");
    }

    #[::core::prelude::v1::test]
    fn the_prompt_stands_on_its_own() {
        for path in PATHS {
            let text = prompt(path);
            for part in [
                path,
                "--mcp",
                "使用者層級",
                "備份",
                "重新啟動",
                "get_app_state",
                &claude_command(path),
                &codex_toml(path),
            ] {
                assert!(text.contains(part), "{part}");
            }
            let found = blocks(&text);
            assert_eq!(found.len(), 3);
            assert_eq!(found[0]["mcp"][SERVER]["command"][0], path);
            assert_eq!(found[1]["mcpServers"][SERVER]["command"], path);
            assert_eq!(found[2]["mcpServers"][SERVER]["command"], path);
        }
    }

    /// The card is shown until it is dismissed and the choice is kept in a
    /// settings file; copying puts exactly the given text on the clipboard.
    #[::core::prelude::v1::test]
    fn copying_gives_feedback_that_goes_away() {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let window = cx.add_window(|w, cx| {
            let input = cx.new(|cx| InputState::new(w, cx));
            let page_input = cx.new(|cx| InputState::new(w, cx));
            Manager::empty(input, page_input)
        });
        window
            .update(&mut cx, |this, _, cx| {
                this.copy("copy-prompt", prompt("C:\\x.exe"), cx)
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()),
            Some(prompt("C:\\x.exe"))
        );
        window
            .update(&mut cx, |this, _, _| {
                assert_eq!(this.copied.as_ref().map(|c| c.0), Some("copy-prompt"))
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        window
            .update(&mut cx, |this, _, _| assert!(this.copied.is_none()))
            .unwrap();
    }
}
