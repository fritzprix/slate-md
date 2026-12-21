use super::zoom_viewer::zoom_step;

#[test]
fn zoom_steps_in_twenty_five_percent_increments() {
    assert_eq!(zoom_step(100, 1), 125);
    assert_eq!(zoom_step(100, -1), 75);
}

#[test]
fn zoom_clamps_at_both_bounds() {
    assert_eq!(zoom_step(400, 1), 400);
    assert_eq!(zoom_step(390, 1), 400);
    assert_eq!(zoom_step(25, -1), 25);
    assert_eq!(zoom_step(30, -1), 25);
}