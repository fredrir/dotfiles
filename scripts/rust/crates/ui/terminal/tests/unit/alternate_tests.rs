use super::*;

#[test]
fn a_fully_open_screen_restores_in_reverse_order() {
    assert_eq!(
        steps(true, true),
        [
            Step::ShowCursor,
            Step::LeaveAlternateScreen,
            Step::DisableRawMode,
        ]
    );
}

#[test]
fn every_undone_step_is_skipped_but_the_cursor_always_comes_back() {
    assert_eq!(steps(false, false), [Step::ShowCursor]);
}
