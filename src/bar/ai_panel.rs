//! Panel "AI Usage": ringkasan pemakaian alat AI lokal dari snapshot pembaca log. Spesifikasi
//! dibangun murni dari `Snapshot` (mudah diuji dan dirender offscreen).

use crate::ai::model::{self, Snapshot, Tool, ToolSummary};
use crate::ai::Reader;
use crate::config::Rgb;
use crate::menu::panel::{Event, Outcome};
use crate::menu::widgets::{PanelSpec, Widget};
use crate::system::Notify;

const ID_SETTINGS: u32 = 1;

pub fn spec(enabled: bool, snap: &Snapshot, now_ms: i64) -> PanelSpec {
    let mut w = vec![Widget::Heading {
        label: "AI Usage".into(),
        accent: None,
        large: true,
    }];
    if !enabled {
        w.push(Widget::Separator);
        w.push(Widget::ActionRow {
            id: ID_SETTINGS,
            label: "Turn on AI Usage in Settings".into(),
            height: 30.0,
        });
        return frame(w);
    }
    if snap.at_ms == 0 {
        message(&mut w, "Reading usage…", None);
    } else if snap.tools.is_empty() {
        message(
            &mut w,
            "No AI tools found",
            Some("Claude Code and Codex logs were not found in your user folder."),
        );
    }
    for t in &snap.tools {
        w.push(Widget::Separator);
        tool_rows(&mut w, t, now_ms);
    }
    if snap.wsl_skipped {
        w.push(Widget::Separator);
        message(
            &mut w,
            "WSL not running",
            Some("Logs inside WSL are skipped until it is running."),
        );
    }
    w.push(Widget::Separator);
    w.push(Widget::ActionRow {
        id: ID_SETTINGS,
        label: "AI Usage Settings…".into(),
        height: 30.0,
    });
    frame(w)
}

/// Pesan keadaan (kosong/dilewati): judul jelas + keterangan opsional.
fn message(w: &mut Vec<Widget>, title: &str, hint: Option<&str>) {
    w.push(Widget::Heading {
        label: title.into(),
        accent: None,
        large: false,
    });
    if let Some(h) = hint {
        w.push(Widget::Paragraph {
            text: h.into(),
            error: false,
        });
    }
}

fn accent_of(tool: Tool) -> Rgb {
    match tool {
        Tool::Claude => Rgb(0xD9, 0x77, 0x57),
        Tool::Codex => Rgb(0x10, 0xA3, 0x7F),
    }
}

fn tool_rows(w: &mut Vec<Widget>, t: &ToolSummary, now_ms: i64) {
    w.push(Widget::Heading {
        label: t.tool.name().into(),
        accent: Some(accent_of(t.tool)),
        large: false,
    });
    let (block_value, block_label) = match t.block {
        Some(b) => (model::fmt_tokens(b.tokens), "5-hour block"),
        None => ("—".to_string(), "No active block"),
    };
    w.push(Widget::StatPair {
        left: (block_value, block_label.into()),
        right: (model::fmt_tokens(t.today), "Today".into()),
    });
    if let Some(b) = t.block {
        w.push(Widget::Meter {
            label: "Block time left".into(),
            right: model::fmt_remaining(b.end_ms - now_ms),
            fraction: ((b.end_ms - now_ms) as f32 / model::BLOCK_MS as f32).clamp(0.0, 1.0),
            warn: false,
        });
    }
    w.push(Widget::KeyValue {
        label: "Last 5 min".into(),
        value: model::fmt_tokens(t.m5),
    });
    w.push(Widget::KeyValue {
        label: "Last 30 min".into(),
        value: model::fmt_tokens(t.m30),
    });
    for l in &t.limits {
        let reset = if l.resets_at > 0 {
            format!(
                " · resets in {}",
                model::fmt_remaining(l.resets_at * 1000 - now_ms)
            )
        } else {
            String::new()
        };
        w.push(Widget::Meter {
            label: format!("{} limit", model::limit_label(l.window_min)),
            right: format!("{:.0}% used{reset}", l.used_percent),
            fraction: l.used_percent / 100.0,
            warn: true,
        });
    }
}

fn frame(widgets: Vec<Widget>) -> PanelSpec {
    PanelSpec {
        width: 328.0,
        radius: crate::tokens::PANEL_R,
        margin: 16.0,
        top_pad: 12.0,
        bottom_pad: 8.0,
        widgets,
        enter_id: None,
        anim: Default::default(),
    }
}

/// Keadaan panel selama terbuka: membaca snapshot terbaru tiap pembaruan berkala.
pub struct AiPanel {
    reader: Option<Reader>,
    open_settings: Notify,
}

impl AiPanel {
    pub fn new(reader: Option<Reader>, open_settings: Notify) -> Self {
        Self {
            reader,
            open_settings,
        }
    }

    pub fn spec(&self) -> PanelSpec {
        match &self.reader {
            Some(r) => spec(true, &r.snapshot(), crate::ai::now_ms()),
            None => spec(false, &Snapshot::default(), 0),
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Refresh => Outcome::Update(self.spec()),
            Event::Click(ID_SETTINGS) => {
                self.open_settings.post(0);
                Outcome::Close
            }
            _ => Outcome::Keep,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::model::{Block, Limit, Tool};

    fn texts(s: &PanelSpec) -> Vec<String> {
        let mut out = Vec::new();
        for w in &s.widgets {
            match w {
                Widget::Heading { label, .. } | Widget::ActionRow { label, .. } => {
                    out.push(label.clone())
                }
                Widget::Paragraph { text, .. } => out.push(text.clone()),
                Widget::KeyValue { label, value } => out.push(format!("{label}: {value}")),
                Widget::StatPair { left, right } => {
                    out.push(format!("{} {}", left.0, left.1));
                    out.push(format!("{} {}", right.0, right.1));
                }
                Widget::Meter { label, right, .. } => out.push(format!("{label}: {right}")),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn off_and_empty_states() {
        let off = texts(&spec(false, &Snapshot::default(), 0));
        assert_eq!(off, ["AI Usage", "Turn on AI Usage in Settings"]);
        let snap = Snapshot {
            at_ms: 1,
            ..Default::default()
        };
        assert!(texts(&spec(true, &snap, 1)).contains(&"No AI tools found".to_string()));
        assert!(texts(&spec(true, &Snapshot::default(), 0)).contains(&"Reading usage…".to_string()));
    }

    #[test]
    fn tool_rows_show_windows_block_limit_and_wsl() {
        let now = 1_000_000_000_000;
        let snap = Snapshot {
            tools: vec![
                ToolSummary {
                    tool: Tool::Claude,
                    m5: 1200,
                    m30: 45_000,
                    today: 2_500_000,
                    block: Some(Block {
                        start_ms: now - 3_600_000,
                        end_ms: now + 2 * 3_600_000 + 300_000,
                        tokens: 98_000,
                    }),
                    limits: vec![],
                },
                ToolSummary {
                    tool: Tool::Codex,
                    m5: 0,
                    m30: 0,
                    today: 10,
                    block: None,
                    limits: vec![Limit {
                        slot: 0,
                        used_percent: 23.4,
                        window_min: 300,
                        resets_at: now / 1000 + 4800,
                    }],
                },
            ],
            wsl_skipped: true,
            at_ms: now,
        };
        let t = texts(&spec(true, &snap, now));
        assert!(t.contains(&"Claude Code".to_string()));
        assert!(t.contains(&"Last 5 min: 1.20K".to_string()));
        assert!(t.contains(&"98.0K 5-hour block".to_string()));
        assert!(t.contains(&"Block time left: 2h 05m".to_string()));
        assert!(t.contains(&"— No active block".to_string()));
        assert!(t.contains(&"5 h limit: 23% used · resets in 1h 20m".to_string()));
        assert!(t.contains(&"WSL not running".to_string()));
    }
}
