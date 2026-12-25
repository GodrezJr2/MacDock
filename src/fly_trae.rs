//! The Trae enterprise quota card: logo + plan, used ¥ of total seat ¥, progress, billing period and reset,
//! and per-model spend (¥ and tokens). Data comes from trae_usage.rs.

use std::sync::Arc;

use crate::flyout::{white, Cmd, Content, Ui, ACCENT};
use crate::i18n::{self, t};
use crate::trae_usage::{self, money, tokens_short, Snapshot};

const GREEN: (u8, u8, u8) = (0x34, 0xC7, 0x59);
const AMBER: (u8, u8, u8) = (0xFF, 0x9F, 0x0A);
const RED: (u8, u8, u8) = (0xFF, 0x45, 0x3A);

fn a((r, g, b): (u8, u8, u8), alpha: u8) -> (u8, u8, u8, u8) {
    (r, g, b, alpha)
}

fn level(pct: f64) -> (u8, u8, u8) {
    if pct >= 90.0 {
        RED
    } else if pct >= 70.0 {
        AMBER
    } else {
        GREEN
    }
}

fn logo_box(ui: &mut Ui, x: f32, y: f32, size: f32) {
    if let Some(pm) = trae_usage::logo() {
        ui.image(&pm, x, y, size, size);
    } else {
        ui.fill(x, y, size, size, size * 0.24, (0x12, 0x1B, 0x18, 255));
        ui.text_mid(x + size * 0.28, y + size / 2.0, "T", size * 0.56, 700, a(GREEN, 255), 0.0);
    }
}

pub struct TraeFly {
    snap: Option<Arc<Snapshot>>,
    gen: u64,
}

impl TraeFly {
    pub fn new() -> TraeFly {
        TraeFly { snap: trae_usage::summary(), gen: trae_usage::generation() }
    }

    fn hero(&self, ui: &mut Ui, y: f32, s: &Snapshot) -> f32 {
        let w = ui.w;
        let x0 = 11.0;
        let iw = w - 22.0;
        let lab_h = ui.line_h(11.5, 500);
        let big_h = ui.line_h(28.0, 600);
        let sub_h = ui.line_h(10.5, 400);
        let card_h = 12.0 + lab_h + 4.0 + big_h + 12.0 + 6.0 + 8.0 + sub_h + 12.0;
        ui.fill(0.0, y, w, card_h, 12.0, white(0x0E));

        let pct = s.pct();
        let col = level(pct);
        ui.text(x0, y + 12.0, t("Seat quota used"), 11.5, 500, white(0xB0), iw - 60.0);
        let ps = format!("{pct:.1}%");
        let pw = ui.text_w(&ps, 12.0, 600);
        ui.text(x0 + iw - pw, y + 12.0, &ps, 12.0, 600, a(col, 255), 0.0);

        let vy = y + 12.0 + lab_h + 4.0;
        let big = format!("¥{}", money(s.used));
        ui.text(x0, vy, &big, 28.0, 600, white(255), iw - 100.0);
        let quota_s = if (s.quota - s.quota.round()).abs() < 1e-6 { format!("{:.0}", s.quota) } else { money(s.quota) };
        let total_s = i18n::fill("of ¥{}", &quota_s);
        ui.text(x0 + ui.text_w(&big, 28.0, 600) + 8.0, vy + big_h - 5.0 - sub_h, &total_s, 12.0, 500, white(0x80), 130.0);

        let bar_y = vy + big_h + 10.0;
        ui.fill(x0, bar_y, iw, 6.0, 3.0, white(0x14));
        let fw = (iw * (pct.clamp(0.0, 100.0) / 100.0) as f32).max(if pct > 0.0 { 6.0 } else { 0.0 });
        ui.fill(x0, bar_y, fw, 6.0, 3.0, a(col, 255));

        let sy = bar_y + 6.0 + 8.0;
        let now = crate::ai_usage::now();
        if s.reset_at > now {
            let left = i18n::fmt!("resets in {}", "{}后重置", crate::ai_usage::span(s.reset_at - now));
            let lw = ui.text_w(&left, 10.5, 400);
            ui.text(x0 + iw - lw, sy, &left, 10.5, 400, white(0x90), 150.0);
            let period = format!("{} ~ {}", s.start_date, s.end_date);
            ui.text(x0, sy, &period, 10.5, 400, white(0x80), iw - lw - 8.0);
        } else {
            ui.text(x0, sy, &format!("{} ~ {}", s.start_date, s.end_date), 10.5, 400, white(0x80), iw);
        }
        y + card_h
    }

    fn models(&self, ui: &mut Ui, mut y: f32, s: &Snapshot) -> f32 {
        const MAX: usize = 8;
        let w = ui.w;
        ui.text(0.0, y, t("Model usage"), 12.0, 600, white(0xD0), 0.0);
        if s.models.len() > 1 {
            let sub = i18n::fmt!("{} models", "{} 个模型", s.models.len());
            let sw = ui.text_w(&sub, 10.5, 400);
            ui.text(w - sw, y + 1.5, &sub, 10.5, 400, white(0x80), 0.0);
        }
        y += ui.line_h(12.0, 600) + 7.0;

        if s.models.is_empty() {
            y += ui.text_wrap(0.0, y, t("No model usage in this billing period."), 11.0, 400, white(0x80), w) + 4.0;
            return y;
        }
        let name_h = ui.line_h(12.0, 600);
        let sub_h = ui.line_h(10.5, 400);
        let row_h = 8.0 + name_h + 2.0 + sub_h + 8.0;
        let max_cost = s.models.first().map(|m| m.cost).unwrap_or(0.0).max(1e-9);
        for (i, m) in s.models.iter().take(MAX).enumerate() {
            ui.fill(0.0, y, w, row_h, 9.0, white(if i % 2 == 0 { 0x0E } else { 0x09 }));
            // soft bar behind the row proportional to the biggest model's spend
            let bw = (w * (m.cost / max_cost) as f32).clamp(0.0, w);
            if bw > 0.0 {
                ui.fill(0.0, y, bw, row_h, 9.0, (ACCENT.0, ACCENT.1, ACCENT.2, 22));
            }
            let cost_s = format!("¥{}", money(m.cost));
            let cw = ui.text_w(&cost_s, 12.0, 600);
            ui.text(w - 10.0 - cw, y + 8.0, &cost_s, 12.0, 600, white(0xF5), 130.0);
            ui.text(10.0, y + 8.0, &m.name, 12.0, 600, white(0xEE), w - 20.0 - cw - 10.0);
            let tok = i18n::fmt!("{} tok", "{} 词元", tokens_short(m.tokens));
            ui.text(10.0, y + 10.0 + name_h, &tok, 10.5, 400, white(0x85), w - 100.0);
            let share = if s.used > 0.0 { m.cost * 100.0 / s.used } else { 0.0 };
            let sh = format!("{share:.1}%");
            let shw = ui.text_w(&sh, 10.5, 400);
            ui.text(w - 10.0 - shw, y + 10.0 + name_h, &sh, 10.5, 400, white(0x85), 80.0);
            y += row_h + 4.0;
        }
        if s.models.len() > MAX {
            let rest: f64 = s.models.iter().skip(MAX).map(|m| m.cost).sum();
            let lab = i18n::fmt!("+{} more models", "另有 {} 个模型", s.models.len() - MAX);
            ui.text(10.0, y + 4.0, &lab, 11.0, 500, white(0xA0), w - 120.0);
            let rs = format!("¥{}", money(rest));
            let rw = ui.text_w(&rs, 11.0, 500);
            ui.text(w - 10.0 - rw, y + 4.0, &rs, 11.0, 500, white(0xA0), 120.0);
            y += ui.line_h(11.0, 500) + 10.0;
        }
        y
    }
}

impl Content for TraeFly {
    fn width(&self) -> f32 {
        384.0
    }
    fn padding(&self) -> (f32, f32) {
        (14.0, 14.0)
    }
    fn period_ms(&self) -> u32 {
        2000
    }
    fn tick(&mut self) {
        let g = trae_usage::generation();
        if g != self.gen || self.snap.is_none() {
            self.gen = g;
            self.snap = trae_usage::summary();
        }
        if trae_usage::fetching() {
            self.gen = u64::MAX; // next tick re-reads once it finishes
        }
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        match id {
            1 => {
                trae_usage::refresh_now();
                Cmd::None
            }
            2 => Cmd::Launch("https://console.enterprise.trae.cn".into()),
            3 => {
                let exe = trae_usage::exe_path();
                if exe.is_empty() { Cmd::None } else { Cmd::Launch(exe) }
            }
            _ => Cmd::None,
        }
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let w = ui.w;
        // header
        logo_box(ui, 0.0, 0.0, 24.0);
        let chip = if self.snap.as_ref().is_some_and(|s| !s.scope.is_empty() || s.has_data) {
            t("Enterprise seat")
        } else {
            "Trae"
        };
        let cw = ui.text_w(chip, 10.5, 600) + 14.0;
        ui.text(32.0, 2.5, t("Trae Usage"), 13.5, 600, white(0xF2), w - 36.0 - cw - 10.0);
        ui.fill(w - cw, 3.0, cw, 19.0, 9.0, (0x34, 0xC7, 0x59, 0x26));
        ui.text_mid(w - cw + 7.0, 12.5, chip, 10.5, 600, a(GREEN, 255), 0.0);
        let mut y = 34.0;

        match self.snap.clone() {
            Some(s) if s.has_data => {
                y = self.hero(ui, y, &s) + 14.0;
                if let Some(n) = &s.note {
                    y += ui.text_wrap(0.0, y, &i18n::fill("Note: {}", n), 10.5, 500, a(AMBER, 255), w) + 6.0;
                }
                y = self.models(ui, y, &s) + 6.0;
            }
            _ => {
                let msg = self.snap.as_ref().and_then(|s| s.note.clone()).unwrap_or_else(|| t("Reading Trae quota…").into());
                y += ui.text_wrap(0.0, y, &msg, 11.5, 500, if self.snap.as_ref().and_then(|s| s.note.as_ref()).is_some() { a(AMBER, 255) } else { white(0x90) }, w) + 10.0;
            }
        }

        ui.divider(y);
        y += 10.0;
        // footer links
        let rh = ui.line_h(11.0, 500) + 6.0;
        let rl_y = y + rh / 2.0;
        let refresh = if trae_usage::fetching() { t("Refreshing…") } else { t("Refresh") };
        let mut fx = 0.0;
        let w1 = ui.text_w(refresh, 11.0, 500) + 12.0;
        let h1 = ui.row(1, fx, y, w1, rh);
        ui.text_mid(fx + 4.0, rl_y, refresh, 11.0, 500, if h1 { white(0xF2) } else { (0x0A, 0x84, 0xFF, 255) }, 0.0);
        fx += w1 + 14.0;

        let con = t("Enterprise console");
        let w2 = ui.text_w(con, 11.0, 500) + 12.0;
        let h2 = ui.row(2, fx, y, w2, rh);
        ui.text_mid(fx + 6.0, rl_y, con, 11.0, 500, if h2 { white(0xF2) } else { white(0xB0) }, 0.0);
        fx += w2 + 14.0;

        if !trae_usage::exe_path().is_empty() {
            let op = t("Open Trae");
            let w3 = ui.text_w(op, 11.0, 500) + 12.0;
            let h3 = ui.row(3, fx, y, w3, rh);
            ui.text_mid(fx + 6.0, rl_y, op, 11.0, 500, if h3 { white(0xF2) } else { white(0xB0) }, 0.0);
        }
        y += rh + 4.0;
        if let Some(s) = &self.snap {
            if s.updated > 0 {
                ui.text(0.0, y, &i18n::fmt!("Updated at {}", "更新于 {}", trae_usage::time_hm(s.updated)), 10.0, 400, white(0x66), w);
                y += ui.line_h(10.0, 400) + 2.0;
            }
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore] // SNAPSHOT visual check: SNAP_DIR=<folder> cargo test trae_snap -- --ignored
    fn trae_sample_snapshot() {
        let now = crate::ai_usage::now();
        let s = Snapshot {
            has_data: true, used: 42.5, quota: 500.0, scope: "saas".into(),
            start_date: "2026-01-01".into(), end_date: "2026-01-31".into(), reset_at: now + 7 * 86400,
            updated: now, note: None,
            models: vec![
                trae_usage::ModelUse { name: "Model-A".into(), cost: 20.125, tokens: 12_000_000 },
                trae_usage::ModelUse { name: "Model-B".into(), cost: 12.5, tokens: 8_300_000 },
                trae_usage::ModelUse { name: "Model-C".into(), cost: 9.875, tokens: 3_200_000 },
            ],
        };
        trae_usage::set_test_snapshot(s);
        let mut fly = TraeFly::new();
        let (w, h, px) = crate::flyout::snapshot(&mut fly, 1.25);
        let dir = std::env::var("SNAP_DIR").unwrap_or_else(|_| ".".into());
        assert!(crate::gfx::save_png(&format!("{dir}\\trae_zh.png"), w, h, &px));
    }
}
