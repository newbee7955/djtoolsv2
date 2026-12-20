//! Presentation-side permissions. Every queued action is checked again by
//! the controller. A requested permission alone never authorizes input.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Role {
    Inactive,
    SharingPending,
    Sharing,
    Watching,
    Controlling,
}

impl Role {
    pub(crate) fn new(session: &str, phase: &str, sharing: bool, control: bool) -> Self {
        if session.is_empty() {
            return Self::Inactive;
        }
        match (phase, sharing, control) {
            ("connecting", true, _) => Self::SharingPending,
            ("connected", true, _) => Self::Sharing,
            ("connected", false, true) => Self::Controlling,
            ("connected", false, false) => Self::Watching,
            _ => Self::Inactive,
        }
    }
    pub(crate) fn indicator(self) -> bool {
        matches!(self, Self::SharingPending | Self::Sharing)
    }
    pub(crate) fn viewer(self) -> bool {
        matches!(self, Self::Watching | Self::Controlling)
    }
    pub(crate) fn input(self, focused: bool, armed: bool, frame: bool, closing: bool) -> bool {
        self == Self::Controlling && focused && armed && frame && !closing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_session_or_pending_consent_sends_nothing() {
        for phase in ["idle", "requesting", "consent", "invalid", ""] {
            for sharing in [false, true] {
                for control in [false, true] {
                    let role = Role::new("session", phase, sharing, control);
                    assert!(!role.input(true, true, true, false));
                    assert!(!role.indicator() && !role.viewer());
                }
            }
        }
        assert_eq!(Role::new("", "connected", false, true), Role::Inactive);
        assert_eq!(Role::new("", "connecting", true, true), Role::Inactive);
    }
    #[test]
    fn input_requires_current_focused_control_surface() {
        for sharing in [false, true] {
            for control in [false, true] {
                let role = Role::new("session", "connected", sharing, control);
                assert_eq!(role.input(true, true, true, false), !sharing && control);
                assert_eq!(role.indicator(), sharing);
                assert_eq!(role.viewer(), !sharing);
                assert!(!role.input(false, true, true, false));
                assert!(!role.input(true, false, true, false));
                assert!(!role.input(true, true, false, false));
                assert!(!role.input(true, true, true, true));
            }
        }
    }
    #[test]
    fn only_sharing_side_needs_an_indicator_before_first_frame() {
        assert!(Role::new("s", "connecting", true, false).indicator());
        assert!(Role::new("s", "connecting", true, true).indicator());
        assert!(!Role::new("s", "connecting", false, true).indicator());
        assert!(!Role::new("s", "connecting", false, true).input(true, true, true, false));
    }
}
