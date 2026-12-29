use draw::Surface;
use font::letters::{STRONG, USUAL};

use crate::Desktop;
use crate::icons::{Icon, SMALL};
use crate::paint::{Area, Paint, color};
use crate::system::{Date, Status, System};
use crate::text::Line;
use crate::windows::WORKSPACES;

const TEXT_Y: i32 = 8;

fn day_of_week(Date { year, month, day, .. }: Date) -> usize {
    const SHIFTS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let year = if month < 3 { year - 1 } else { year };
    let shift = SHIFTS[(month - 1).clamp(0, 11) as usize];
    (year + year / 4 - year / 100 + year / 400 + shift + day).rem_euclid(7) as usize
}

pub fn date_and_time(date: Date) -> Line {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (day, month) = (DAYS[day_of_week(date)], MONTHS[(date.month - 1).clamp(0, 11) as usize]);
    Line::format(format_args!("{day} {} {month}   {:02}:{:02}", date.day, date.hour, date.minute))
}

impl<S: System> Desktop<S> {
    pub fn draw_bar(&self, surface: &mut Surface) {
        const STRENGTH: u32 = 205;
        let layout = &self.layout;
        surface.rounded(layout.bar().into(), 0, color::BAR, STRENGTH);
        surface.heading(layout.start_label().x + 8, TEXT_Y, b"OS-DEV", color::TEXT);
        for index in 0..WORKSPACES {
            let area = layout.workspace(index);
            let is_current = index == self.windows.current();
            if is_current {
                surface.tile(area, 7, color::SELECTED);
            }
            let color = match self.windows.count_in(index) {
                _ if is_current => color::ACCENT,
                0 => color::FAINT_TEXT,
                _ => color::DIM_TEXT,
            };
            surface.label(area.x + 8, TEXT_Y, &[b'1' + index as u8], color);
        }
        let (clock, time) = (layout.clock(), date_and_time(self.system.date()));
        surface.heading(clock.x + (clock.width - STRONG.width(time.get())) / 2, TEXT_Y, time.get(), color::TEXT);
        self.draw_status(surface, layout.status());
    }

    fn draw_status(&self, surface: &mut Surface, area: Area) {
        const GAP: i32 = 14;
        let Status { has_wifi, volume, battery } = self.status;
        let mut right = area.right() - GAP;
        let mut add = |icon: Icon, text: Line| {
            if !text.is_empty() {
                right -= USUAL.width(text.get());
                surface.label(right, TEXT_Y, text.get(), color::TEXT);
                right -= 5;
            }
            right -= SMALL as i32;
            self.catalog.icons().draw(surface, icon, right, (area.height - SMALL as i32) / 2, SMALL);
            right -= GAP;
        };
        if let Some((percent, is_charging)) = battery {
            add(Icon::Battery, Line::format(format_args!("{percent}%{}", if is_charging { " +" } else { "" })));
        }
        match volume {
            Some(0) => add(Icon::Muted, Line::EMPTY),
            Some(percent) => add(Icon::Volume, Line::format(format_args!("{percent}%"))),
            None => {}
        }
        if let Some(is_joined) = has_wifi {
            add(if is_joined { Icon::Wifi } else { Icon::NoWifi }, Line::EMPTY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_knows_the_day() {
        let shown =
            |year, month, day| date_and_time(Date { year, month, day, hour: 9, minute: 5, second: 0 }).get().to_vec();
        assert_eq!(shown(2026, 12, 28), b"Mon 28 Dec   09:05");
        assert_eq!(shown(2000, 2, 29), b"Tue 29 Feb   09:05");
        assert_eq!(shown(2027, 1, 1), b"Fri 1 Jan   09:05");
    }
}
