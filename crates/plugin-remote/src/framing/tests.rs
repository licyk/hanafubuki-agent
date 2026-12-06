use super::*;

fn text(frames: Vec<Vec<u8>>) -> Vec<String> {
    frames
        .into_iter()
        .map(|frame| frame_text(frame).expect("fixture frames are UTF-8"))
        .collect()
}

#[test]
fn several_frames_in_one_chunk_are_all_returned() {
    let mut decoder = FrameDecoder::default();
    let frames = decoder.push(b"{\"a\":1}\n{\"b\":2}\n");
    assert_eq!(text(frames), vec!["{\"a\":1}", "{\"b\":2}"]);
}

#[test]
fn a_frame_split_across_chunks_is_joined() {
    let mut decoder = FrameDecoder::default();
    assert!(decoder.push(b"{\"hel").is_empty());
    let frames = decoder.push(b"lo\":true}\n");
    assert_eq!(text(frames), vec!["{\"hello\":true}"]);
}

#[test]
fn a_multibyte_character_split_across_chunks_survives() {
    let mut decoder = FrameDecoder::default();
    let frame = "{\"text\":\"中文\"}\n".as_bytes().to_vec();
    // Split inside the second character's three bytes.
    let split = frame
        .windows(2)
        .position(|pair| pair[0] == 0xe6 && pair[1] == 0x96)
        .expect("the fixture holds a multi-byte character")
        + 2;
    assert!(decoder.push(&frame[..split]).is_empty());
    let frames = decoder.push(&frame[split..]);
    assert_eq!(text(frames), vec!["{\"text\":\"中文\"}"]);
}

#[test]
fn blank_lines_and_a_trailing_carriage_return_are_dropped() {
    let mut decoder = FrameDecoder::default();
    let frames = decoder.push(b"\n{\"a\":1}\r\n\n  \n");
    assert_eq!(text(frames), vec!["{\"a\":1}"]);
}

#[test]
fn an_unterminated_frame_is_held_until_its_newline() {
    let mut decoder = FrameDecoder::default();
    assert!(decoder.push(b"{\"a\":1}").is_empty());
    assert_eq!(text(decoder.push(b"\n")), vec!["{\"a\":1}"]);
}

#[test]
fn a_frame_that_is_not_utf8_is_an_error_not_a_panic() {
    let mut decoder = FrameDecoder::default();
    let frames = decoder.push(b"\xff\xfe\n");
    assert_eq!(frames.len(), 1);
    assert!(frame_text(frames.into_iter().next().unwrap_or_default()).is_err());
}
