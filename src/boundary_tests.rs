use super::{LIMIT, bounded, parser, verify};
use std::io::{Read, repeat};

#[test]
fn streamed_ir_obeys_the_limit_and_requires_utf8() {
    assert_eq!(
        bounded(repeat(b' ').take(LIMIT)).unwrap().len() as u64,
        LIMIT
    );
    assert_eq!(
        bounded(repeat(b' ').take(LIMIT + 1)).unwrap_err(),
        "module too large"
    );
    assert_eq!(bounded(&[0xff][..]).unwrap_err(), "cannot read UTF-8 IR");
}

#[test]
fn verification_rejects_wrong_words_and_bytes_independently() {
    let module = parser::parse("define i8 @plain() {\nret i8 42\n}\ndefine i8 @set(i8 %x, ptr %p) {\nstore i8 %x, ptr %p\nret i8 42\n}").unwrap();
    let mismatch = "optimizer and baseline results differ";
    assert_eq!(
        verify::check(&module, "plain", &[], 100, 41, None).unwrap_err(),
        mismatch
    );
    for (word, byte) in [(41, 11), (42, 7)] {
        assert_eq!(
            verify::check(&module, "set", &[11], 100, word, Some((1, &[7], &[byte]))).unwrap_err(),
            mismatch
        );
    }
}

#[cfg(unix)]
#[test]
fn expired_deadline_stops_a_running_child() {
    let error =
        super::process::status(std::process::Command::new("sleep").arg("30"), 0).unwrap_err();
    assert_eq!(error, "tool deadline exceeded");
}
