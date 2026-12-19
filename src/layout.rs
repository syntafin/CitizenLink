use serde::{Deserialize, Serialize};

pub const DISCORD_FIELD_MAX_CHARS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPreset {
    #[default]
    Standard,
    Compact,
    DetailedPilot,
    PrivacyStreamer,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceBlock {
    ModeAndSystem,
    Location,
    RegionOrShard,
    DownedStatus,
    ShipAndRole,
    OperatorMode,
    FlightAndQuantum,
    ActiveContract,
    CombatStatus,
    ShipHealth,
    CrimeStat,
    EnvironmentAndVitals,
    BalanceAuec,
    DebugPerf,
}

impl PresenceBlock {
    pub const ALL: &'static [PresenceBlock] = &[
        PresenceBlock::ModeAndSystem,
        PresenceBlock::Location,
        PresenceBlock::RegionOrShard,
        PresenceBlock::DownedStatus,
        PresenceBlock::ShipAndRole,
        PresenceBlock::OperatorMode,
        PresenceBlock::FlightAndQuantum,
        PresenceBlock::ActiveContract,
        PresenceBlock::CombatStatus,
        PresenceBlock::ShipHealth,
        PresenceBlock::CrimeStat,
        PresenceBlock::EnvironmentAndVitals,
        PresenceBlock::BalanceAuec,
        PresenceBlock::DebugPerf,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockSlot {
    Details,
    State,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SeparatorStyle {
    #[default]
    Bullet,
    Pipe,
    Dash,
    Slash,
}

impl SeparatorStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bullet => " • ",
            Self::Pipe => " | ",
            Self::Dash => " — ",
            Self::Slash => " / ",
        }
    }

    #[allow(dead_code)]
    pub fn preview_symbol(self) -> &'static str {
        match self {
            Self::Bullet => "•",
            Self::Pipe => "|",
            Self::Dash => "—",
            Self::Slash => "/",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LocationDetail {
    #[default]
    Short,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LargeImageMode {
    #[default]
    StarCitizenLogo,
    ManufacturerWhenSeated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LargeTextMode {
    #[default]
    ModeAndBuild,
    PlayerAndLocation,
    FullLocationPath,
    ShipName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SmallImageMode {
    #[default]
    ManufacturerWhenSeated,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SmallTextMode {
    #[default]
    ShipName,
    RoleAndShip,
    OperatorMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimerMode {
    #[default]
    ModeElapsed,
    SessionElapsed,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceLayout {
    #[serde(default)]
    pub preset: LayoutPreset,
    #[serde(default = "default_details_blocks")]
    pub details_blocks: Vec<PresenceBlock>,
    #[serde(default = "default_state_blocks")]
    pub state_blocks: Vec<PresenceBlock>,
    #[serde(default)]
    pub separator: SeparatorStyle,
    #[serde(default)]
    pub location_detail: LocationDetail,
    #[serde(default)]
    pub large_image: LargeImageMode,
    #[serde(default)]
    pub large_text: LargeTextMode,
    #[serde(default)]
    pub small_image: SmallImageMode,
    #[serde(default)]
    pub small_text: SmallTextMode,
    #[serde(default)]
    pub timer: TimerMode,
}

fn default_details_blocks() -> Vec<PresenceBlock> {
    vec![
        PresenceBlock::ModeAndSystem,
        PresenceBlock::RegionOrShard,
        PresenceBlock::Location,
    ]
}

fn default_state_blocks() -> Vec<PresenceBlock> {
    vec![
        PresenceBlock::DownedStatus,
        PresenceBlock::ShipAndRole,
        PresenceBlock::OperatorMode,
        PresenceBlock::FlightAndQuantum,
    ]
}

impl Default for PresenceLayout {
    fn default() -> Self {
        Self::from_preset(LayoutPreset::Standard)
    }
}

impl PresenceLayout {
    pub fn from_preset(preset: LayoutPreset) -> Self {
        match preset {
            LayoutPreset::Standard | LayoutPreset::Custom => Self {
                preset,
                details_blocks: default_details_blocks(),
                state_blocks: default_state_blocks(),
                separator: SeparatorStyle::Bullet,
                location_detail: LocationDetail::Short,
                large_image: LargeImageMode::StarCitizenLogo,
                large_text: LargeTextMode::ModeAndBuild,
                small_image: SmallImageMode::ManufacturerWhenSeated,
                small_text: SmallTextMode::ShipName,
                timer: TimerMode::ModeElapsed,
            },
            LayoutPreset::Compact => Self {
                preset: LayoutPreset::Compact,
                details_blocks: vec![PresenceBlock::ModeAndSystem],
                state_blocks: vec![PresenceBlock::DownedStatus, PresenceBlock::ShipAndRole],
                separator: SeparatorStyle::Bullet,
                location_detail: LocationDetail::Short,
                large_image: LargeImageMode::StarCitizenLogo,
                large_text: LargeTextMode::ModeAndBuild,
                small_image: SmallImageMode::ManufacturerWhenSeated,
                small_text: SmallTextMode::ShipName,
                timer: TimerMode::ModeElapsed,
            },
            LayoutPreset::DetailedPilot => Self {
                preset: LayoutPreset::DetailedPilot,
                details_blocks: vec![
                    PresenceBlock::ModeAndSystem,
                    PresenceBlock::RegionOrShard,
                    PresenceBlock::Location,
                ],
                state_blocks: vec![
                    PresenceBlock::DownedStatus,
                    PresenceBlock::ShipAndRole,
                    PresenceBlock::OperatorMode,
                    PresenceBlock::FlightAndQuantum,
                    PresenceBlock::ActiveContract,
                ],
                separator: SeparatorStyle::Bullet,
                location_detail: LocationDetail::Full,
                large_image: LargeImageMode::StarCitizenLogo,
                large_text: LargeTextMode::FullLocationPath,
                small_image: SmallImageMode::ManufacturerWhenSeated,
                small_text: SmallTextMode::RoleAndShip,
                timer: TimerMode::ModeElapsed,
            },
            LayoutPreset::PrivacyStreamer => Self {
                preset: LayoutPreset::PrivacyStreamer,
                details_blocks: vec![PresenceBlock::ModeAndSystem],
                state_blocks: vec![
                    PresenceBlock::ShipAndRole,
                    PresenceBlock::OperatorMode,
                ],
                separator: SeparatorStyle::Pipe,
                location_detail: LocationDetail::Short,
                large_image: LargeImageMode::StarCitizenLogo,
                large_text: LargeTextMode::ModeAndBuild,
                small_image: SmallImageMode::ManufacturerWhenSeated,
                small_text: SmallTextMode::ShipName,
                timer: TimerMode::SessionElapsed,
            },
        }
    }

    pub fn apply_preset(&mut self, preset: LayoutPreset) {
        if preset == LayoutPreset::Custom {
            self.preset = LayoutPreset::Custom;
            return;
        }
        *self = Self::from_preset(preset);
    }

    pub fn slot_of(&self, block: PresenceBlock) -> BlockSlot {
        if self.details_blocks.contains(&block) {
            BlockSlot::Details
        } else if self.state_blocks.contains(&block) {
            BlockSlot::State
        } else {
            BlockSlot::Hidden
        }
    }

    pub fn set_block_slot(&mut self, block: PresenceBlock, slot: BlockSlot) {
        self.details_blocks.retain(|b| *b != block);
        self.state_blocks.retain(|b| *b != block);
        match slot {
            BlockSlot::Details => self.details_blocks.push(block),
            BlockSlot::State => self.state_blocks.push(block),
            BlockSlot::Hidden => {}
        }
        self.preset = LayoutPreset::Custom;
    }

    pub fn move_block(&mut self, block: PresenceBlock, delta: isize) {
        let list = if self.details_blocks.contains(&block) {
            &mut self.details_blocks
        } else if self.state_blocks.contains(&block) {
            &mut self.state_blocks
        } else {
            return;
        };

        let Some(pos) = list.iter().position(|b| *b == block) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= list.len() {
            return;
        }
        list.swap(pos, target as usize);
        self.preset = LayoutPreset::Custom;
    }

    pub fn mark_custom(&mut self) {
        self.preset = LayoutPreset::Custom;
    }
}

/// Kürzt einen String UTF-8-sicher auf maximal `DISCORD_FIELD_MAX_CHARS` Zeichen (mit `…`).
pub fn truncate_discord_field(text: &str) -> String {
    let count = text.chars().count();
    if count <= DISCORD_FIELD_MAX_CHARS {
        return text.to_string();
    }
    let mut out: String = text
        .chars()
        .take(DISCORD_FIELD_MAX_CHARS.saturating_sub(1))
        .collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_assignment_and_reordering_work() {
        let mut layout = PresenceLayout::from_preset(LayoutPreset::Standard);
        assert_eq!(layout.slot_of(PresenceBlock::ActiveContract), BlockSlot::Hidden);

        layout.set_block_slot(PresenceBlock::ActiveContract, BlockSlot::State);
        assert_eq!(layout.preset, LayoutPreset::Custom);
        assert_eq!(layout.slot_of(PresenceBlock::ActiveContract), BlockSlot::State);

        let last_idx = layout.state_blocks.len() - 1;
        assert_eq!(layout.state_blocks[last_idx], PresenceBlock::ActiveContract);
        layout.move_block(PresenceBlock::ActiveContract, -1);
        assert_eq!(
            layout.state_blocks[last_idx - 1],
            PresenceBlock::ActiveContract
        );
    }

    #[test]
    fn truncates_utf8_safely_to_128_chars() {
        let long = "Ä".repeat(140);
        let truncated = truncate_discord_field(&long);
        assert_eq!(truncated.chars().count(), DISCORD_FIELD_MAX_CHARS);
        assert!(truncated.ends_with('…'));
    }
}
