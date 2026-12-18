use waja_ai::SseLines;

const FIXTURE: &[u8] = include_bytes!("../fixtures/chat_tool_call.sse");

fn all(chunks: &[&[u8]]) -> Vec<String> {
    let mut lines = SseLines::new();
    let mut out = Vec::new();
    for chunk in chunks {
        out.extend(lines.push(chunk));
    }
    out.extend(lines.finish());
    out
}

#[test]
fn only_data_lines_come_out() {
    let got = all(&[b"event: x\ndata: 1\n\n: ping\ndata: [DONE]\ndata: 2\r\n"]);
    assert_eq!(got, ["1", "2"]);
}

#[test]
fn a_last_line_without_a_break_comes_out_at_finish() {
    assert_eq!(all(&[b"data: 1\ndata:  tail "]), ["1", "tail"]);
}

#[test]
fn a_split_anywhere_gives_the_same_lines() {
    let whole = all(&[FIXTURE]);
    assert_eq!(whole.len(), 6);
    for cut in 0..=FIXTURE.len() {
        let (a, b) = FIXTURE.split_at(cut);
        assert_eq!(all(&[a, b]), whole, "cut at {cut}");
    }
}
