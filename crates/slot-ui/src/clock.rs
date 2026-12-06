use crate::canvas::{out_h, out_w};
use slot_i18n::Language;
use slot_gfx::{Draw, TexId};
use slot_store::{
    civil_from_days, days_from_civil, days_in_month, parse_stamp, UTC_OFFSET_MAX, UTC_OFFSET_MIN,
};

use crate::keyboard as kb;
use crate::plate::{centred_hints, hint_width, UndoFace, HINT_H, LEGEND_GAP};
use crate::switch_style as sw;

const DAY: i64 = 86_400;

const YEAR_MIN: i64 = 2000;
const YEAR_MAX: i64 = 2099;

const OFFSET_STEP: i64 = 30;

const CELLS: [u32; 11] = [88, 22, 52, 22, 52, 36, 52, 22, 52, 36, 128];
const FIELD_CELL: [usize; 6] = [0, 2, 4, 6, 8, 10];

const PICKER_H: u32 = 44;
const PICKER_PX: f32 = 30.0;
const PICKER_MIN_PX: f32 = 12.0;
const CARET_H: f32 = 4.0;
const CARET_GAP: f32 = 6.0;
const HINT_DROP: f32 = 48.0;

const SET_CLOCK_KEY: &str = "A";
const MONTHS_EN: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

pub fn clock_label(stamp: &str) -> String {
    parse_stamp(stamp).map(hhmm).unwrap_or_default()
}

pub fn hhmm(secs: i64) -> String {
    let rem = secs.rem_euclid(DAY);
    format!("{:02}:{:02}", rem / 3600, rem / 60 % 60)
}

const MONTHS: [&str; 12] = [
    "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
];

pub fn date_time_text(secs: i64, lang: Language) -> String {
    let (_, month, day) = civil_from_days(secs.div_euclid(DAY));
    let index = (month - 1) as usize;
    match lang {
        Language::ZhCn => {
            let name = MONTHS.get(index).copied().unwrap_or_default();
            format!("{name}{day}日 {}", hhmm(secs))
        }
        Language::EnUs => {
            let name = MONTHS_EN.get(index).copied().unwrap_or_default();
            format!("{name} {day} {}", hhmm(secs))
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Field {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Offset,
}

impl Field {
    pub const ALL: [Field; 6] = [
        Field::Year,
        Field::Month,
        Field::Day,
        Field::Hour,
        Field::Minute,
        Field::Offset,
    ];
}

#[derive(Clone, Debug)]
pub struct ClockPicker {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    offset_min: i64,
    cursor: usize,
    show_offset: bool,
}

impl ClockPicker {
    pub fn from_secs(secs: i64) -> Self {
        let (year, month, day) = civil_from_days(secs.div_euclid(DAY));
        let rem = secs.rem_euclid(DAY);
        ClockPicker {
            year: year.clamp(YEAR_MIN, YEAR_MAX),
            month,
            day,
            hour: rem / 3600,
            minute: rem / 60 % 60,
            offset_min: 0,
            cursor: 0,
            show_offset: true,
        }
    }

    pub fn local(utc: i64, offset_min: i16) -> Self {
        let offset = i64::from(offset_min);
        ClockPicker {
            offset_min: offset,
            show_offset: true,
            ..ClockPicker::from_secs(utc + offset * 60)
        }
    }

    pub fn from_ymd(year: i64, month: i64, day: i64) -> Self {
        ClockPicker {
            year: year.clamp(YEAR_MIN, YEAR_MAX),
            month,
            day,
            hour: 0,
            minute: 0,
            offset_min: 0,
            cursor: 0,
            show_offset: true,
        }
    }

    /// The first-boot clock screen only needs the wall-clock fields; the
    /// timezone is filled by the network lookup (or left at the Beijing
    /// default), so it is not an explicit user choice.
    pub fn without_offset(mut self) -> Self {
        self.show_offset = false;
        self.cursor = 0;
        self
    }

    pub fn secs(&self) -> i64 {
        let local = days_from_civil(self.year, self.month, self.day) * DAY
            + self.hour * 3600
            + self.minute * 60;
        local - self.offset_min * 60
    }

    pub fn offset_min(&self) -> i64 {
        self.offset_min
    }

    pub fn month(&self) -> i64 {
        self.month
    }

    pub fn day(&self) -> i64 {
        self.day
    }

    pub fn cursor(&self) -> Field {
        Field::ALL[self.cursor]
    }

    pub fn field(&mut self, field: Field) {
        self.cursor = Field::ALL.iter().position(|f| *f == field).unwrap_or(0);
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        let last = if self.show_offset { Field::ALL.len() - 1 } else { 4 };
        self.cursor = (self.cursor + 1).min(last);
    }

    pub fn up(&mut self) {
        self.step(1);
    }

    pub fn down(&mut self) {
        self.step(-1);
    }

    fn step(&mut self, by: i64) {
        match self.cursor() {
            Field::Year => self.year = wrap(self.year + by, YEAR_MIN, YEAR_MAX),
            Field::Month => self.month = wrap(self.month + by, 1, 12),
            Field::Day => self.day = wrap(self.day + by, 1, days_in_month(self.year, self.month)),
            Field::Hour => self.hour = wrap(self.hour + by, 0, 23),
            Field::Minute => self.minute = wrap(self.minute + by, 0, 59),
            Field::Offset if self.show_offset => {
                self.offset_min = (self.offset_min + by * OFFSET_STEP)
                    .clamp(i64::from(UTC_OFFSET_MIN), i64::from(UTC_OFFSET_MAX))
            }
            Field::Offset => {}
        }
        self.day = self.day.min(days_in_month(self.year, self.month));
    }

    pub fn text(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02} {}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.offset_text()
        )
    }

    /// The date/time line as a row of rounded Switch-style field cards with
    /// white digits.  The selected field's red underline is drawn by [`draw`].
    pub fn face(&self) -> UndoFace {
        let w = picker_w(self.show_offset);
        let mut face = UndoFace {
            rgba: vec![0u8; (w * PICKER_H * 4) as usize],
            w,
            h: PICKER_H,
        };
        for &field in FIELD_CELL.iter() {
            if !self.show_offset && field == 10 {
                continue;
            }
            let x = cell_x(field) as f32 + 2.0;
            let cw = CELLS[field] as f32 - 4.0;
            let ch = PICKER_H as f32 - 8.0;
            sw::fill_round(&mut face, x, 4.0, cw, ch, 8.0, sw::surface_border());
            sw::fill_round(
                &mut face,
                x + 1.0,
                5.0,
                cw - 2.0,
                ch - 2.0,
                7.0,
                sw::surface(),
            );
        }
        for (i, cell) in CELLS.iter().enumerate() {
            if !self.show_offset && i == 10 {
                continue;
            }
            let text = self.cell_text(i);
            if text.is_empty() {
                continue;
            }
            let ink = if FIELD_CELL.contains(&i) {
                sw::ink()
            } else {
                sw::ink_dim()
            };
            kb::draw_box(
                &mut face,
                &text,
                PICKER_PX,
                PICKER_MIN_PX,
                cell_x(i) as f32,
                0.0,
                *cell as f32,
                PICKER_H as f32,
                ink,
            );
        }
        face
    }

    fn cell_text(&self, cell: usize) -> String {
        match cell {
            0 => format!("{:04}", self.year),
            1 | 3 => "-".into(),
            2 => format!("{:02}", self.month),
            4 => format!("{:02}", self.day),
            6 => format!("{:02}", self.hour),
            7 => ":".into(),
            8 => format!("{:02}", self.minute),
            10 => format!("UTC{}", self.offset_text()),
            _ => String::new(),
        }
    }

    fn offset_text(&self) -> String {
        let sign = if self.offset_min < 0 { '-' } else { '+' };
        let mins = self.offset_min.abs();
        format!("{sign}{:02}:{:02}", mins / 60, mins % 60)
    }

    pub fn draw(
        &self,
        line: Option<TexId>,
        hint: Option<TexId>,
        back: Option<(TexId, u32)>,
        lang: Language,
        out: &mut Vec<Draw>,
    ) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: out_w() as f32,
            h: out_h() as f32,
            colour: colour(sw::bg()),
        });
        let w = picker_w(self.show_offset) as f32;
        let x = (out_w() as f32 - w) / 2.0;
        let y = (out_h() as f32 - PICKER_H as f32) / 2.0 - HINT_DROP / 2.0;
        if let Some(tex) = line {
            out.push(Draw::Tex {
                x,
                y,
                w,
                h: PICKER_H as f32,
                tex,
                alpha: 1.0,
            });
        }
        let cell = FIELD_CELL[self.cursor];
        out.push(Draw::Rect {
            x: x + cell_x(cell) as f32 + 6.0,
            y: y + PICKER_H as f32 + CARET_GAP,
            w: CELLS[cell] as f32 - 12.0,
            h: CARET_H,
            colour: colour([sw::accent()[0], sw::accent()[1], sw::accent()[2], 255]),
        });
        let hint_y = y + PICKER_H as f32 + HINT_DROP;
        let hw = hint_width(SET_CLOCK_KEY, set_clock_label(lang));
        let (Some(back), Some(tex)) = (back, hint) else {
            if let Some(tex) = hint {
                out.push(Draw::Tex {
                    x: (out_w() as f32 - hw as f32) / 2.0,
                    y: hint_y,
                    w: hw as f32,
                    h: HINT_H as f32,
                    tex,
                    alpha: 1.0,
                });
            }
            return;
        };
        for (tex, w, x) in centred_hints(&[back, (tex, hw)], LEGEND_GAP) {
            out.push(Draw::Tex {
                x,
                y: hint_y,
                w: w as f32,
                h: HINT_H as f32,
                tex,
                alpha: 1.0,
            });
        }
    }
}

pub fn set_clock_hint_face(lang: Language) -> UndoFace {
    crate::plate::hint_face(SET_CLOCK_KEY, set_clock_label(lang))
}

fn set_clock_label(lang: Language) -> &'static str {
    slot_i18n::t(lang, "device.app.clock.set_time")
}

fn picker_w(show_offset: bool) -> u32 {
    CELLS[..if show_offset { CELLS.len() } else { 10 }]
        .iter()
        .sum()
}

fn cell_x(cell: usize) -> u32 {
    CELLS[..cell].iter().sum()
}

fn wrap(v: i64, lo: i64, hi: i64) -> i64 {
    (v - lo).rem_euclid(hi - lo + 1) + lo
}

fn colour(c: [u8; 4]) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        c[3] as f32 / 255.0,
    ]
}
