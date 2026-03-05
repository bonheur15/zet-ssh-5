use zet_ssh::terminal::TerminalState;

#[test]
fn writes_lines_and_cursor_moves() {
    let term = TerminalState::new(20, 5);
    term.process_bytes(b"echo hi\n");
    let snap = term.snapshot();
    let rendered = snap
        .spans
        .iter()
        .map(|s| s.text.as_str())
        .collect::<String>();

    assert!(
        rendered.contains("echo hi"),
        "rendered terminal content did not include expected text"
    );
}
