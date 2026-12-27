//! RUSTSEC-2026-0724: a D-Bus message with an unknown header field or flag is read, not an error that ends the
//! connection. The repair is in `vendor/zbus`.

use zbus::message::Header;
use zbus::zvariant::serialized::Context;
use zbus::zvariant::{LE, ObjectPath, Value, to_bytes};

const SIGNAL: u8 = 4;
const NO_REPLY_EXPECTED: u8 = 1;

/// The member name in the header of a signal with `flags` and one more field, or why it is not read.
fn read(flags: u8, extra: (u8, Value<'_>)) -> Result<String, String> {
    let path = ObjectPath::from_static_str_unchecked("/org/test");
    let fields = vec![
        (1u8, Value::from(path)),
        (2, Value::from("org.test.Interface")),
        extra,
        (3, Value::from("Changed")),
    ];
    let header = (b'l', SIGNAL, flags, 1u8, 0u32, 7u32, fields);
    let bytes = to_bytes(Context::new_dbus(LE, 0), &header).expect("header");
    let read = bytes.deserialize::<Header<'_>>();
    let (header, _) = read.map_err(|err| err.to_string())?;
    assert_eq!(
        header.primary().flags().bits(),
        flags & 7,
        "the known flags"
    );
    Ok(header.member().expect("member").to_string())
}

#[test]
fn unknown_header_fields_and_flags_are_ignored() {
    let sender = || (7, Value::from(":1.5"));
    let changed = Ok("Changed".to_owned());
    assert_eq!(read(NO_REPLY_EXPECTED, sender()), changed);
    assert_eq!(read(NO_REPLY_EXPECTED, (77, Value::from(5u32))), changed);
    assert_eq!(read(0, (255, Value::from(vec!["a", "b"]))), changed);
    assert_eq!(read(NO_REPLY_EXPECTED | 0x80, sender()), changed);
}

#[test]
fn a_broken_header_is_still_refused() {
    assert!(read(0, (0, Value::from(5u32))).is_err(), "code 0");
    assert!(
        read(0, (7, Value::from(5u32))).is_err(),
        "a sender that is a number"
    );
}
