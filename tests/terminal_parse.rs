use zet_ssh::terminal::TerminalState;

#[test]
fn writes_lines_and_cursor_moves() {
    let term = TerminalState::new(20, 5);
    term.process_bytes(b"echo hi\n");
    let snap = term.snapshot();
    assert!(
        snap.lines.iter().any(|l| l.contains("echo hi")),
        "lines={:?}",
        snap.lines
    );
}
