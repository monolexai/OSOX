use crate::sidebar::Mark;
use crate::theme::Appearance;
use ox_status::Activity;

pub(crate) const BREATH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
pub(crate) const BREATH_PEAK: u8 = 11;

pub(crate) fn breath_step(elapsed: std::time::Duration) -> u8 {
    ((elapsed.as_millis() / BREATH_INTERVAL.as_millis() + u128::from(BREATH_PEAK)) % 22) as u8
}

pub(crate) fn breath_weight(step: u8) -> f64 {
    let phase = f64::from(step % 22) / 22.0;
    0.55 + 0.45 * (0.5 - 0.5 * (phase * std::f64::consts::TAU).cos())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Working,
    Ready,
    Current,
    Complete,
    Attention,
    Interrupted,
    Unavailable,
}

impl Role {
    pub(crate) fn index(self, appearance: Appearance) -> u8 {
        match (self, appearance) {
            (Self::Working, Appearance::Dark) => 110,
            (Self::Working, Appearance::Light) => 67,
            (Self::Ready, Appearance::Dark) => 244,
            (Self::Ready, Appearance::Light) => 243,
            (Self::Current, Appearance::Dark) => 109,
            (Self::Current, Appearance::Light) => 66,
            (Self::Complete, Appearance::Dark) => 108,
            (Self::Complete, Appearance::Light) => 65,
            (Self::Attention, Appearance::Dark) => 179,
            (Self::Attention, Appearance::Light) => 130,
            (Self::Interrupted, Appearance::Dark) => 174,
            (Self::Interrupted, Appearance::Light) => 131,
            (Self::Unavailable, Appearance::Dark) => 242,
            (Self::Unavailable, Appearance::Light) => 245,
        }
    }
}

pub(crate) fn native(mark: Mark) -> Role {
    match mark {
        Mark::Working => Role::Working,
        Mark::Idle => Role::Ready,
        Mark::This => Role::Current,
        Mark::Ended => Role::Complete,
        Mark::Blocked => Role::Attention,
        Mark::Interrupted => Role::Interrupted,
        Mark::Unknown | Mark::Gone => Role::Unavailable,
    }
}

pub(crate) fn estimate(activity: Activity) -> Role {
    match activity {
        Activity::Exploring | Activity::Editing | Activity::Verifying | Activity::Other => Role::Working,
        Activity::NeedsInput | Activity::NeedsReview => Role::Attention,
        Activity::CheckProgress => Role::Interrupted,
    }
}

pub(crate) fn plugin(tone: ox_status::Tone) -> Role {
    match tone {
        ox_status::Tone::Working => Role::Working,
        ox_status::Tone::Attention => Role::Attention,
        ox_status::Tone::Problem => Role::Interrupted,
        ox_status::Tone::Quiet => Role::Ready,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    pub role: Role,
    detail_start: Option<usize>,
}

impl Line {
    pub fn new(role: Role, text: String) -> Self { Self { text, role, detail_start:None } }
    pub fn render(&self) -> String {
        let (label,detail)=self.detail_start.map_or((self.text.as_str(),""),|at| self.text.split_at(at));
        let label=crate::palette::styled(label,crate::palette::Style::Status(self.role));
        if detail.is_empty() { label } else { format!("{label}{}",crate::palette::styled(detail,crate::palette::Style::Metadata)) }
    }
}

