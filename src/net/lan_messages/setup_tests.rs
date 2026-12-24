use super::*;
use crate::net::lan_messages::LanPayload;
#[test]
fn bounded_views_preserve_reserved_bytes() {
    let options =
        LanMessage::options("Host", &[0xc1, 0x80, 0x80, 0x80], 0x87654321, 0xabcdef01).unwrap();
    let LanPayload::Options(fields) = options.payload() else {
        panic!("options payload");
    };
    assert_eq!(fields.text, [0xc1, 0x80, 0x80, 0x80]);
    assert_eq!(
        (fields.color, fields.game_name_hash),
        (0x87654321, 0xabcdef01)
    );
    assert!(LanMessage::options("Host", &[b'x'; 399], 0, 0).is_ok());
    assert!(LanMessage::options("Host", &[b'x'; 400], 0, 0).is_err());
    let mut bytes = options.into_bytes();
    bytes[0x20] = 0xa5;
    assert_eq!(LanMessage::from_bytes(bytes).into_bytes(), bytes);
    assert_eq!(
        LanMessage::go(-1).payload(),
        LanPayload::Go { max_ahead: -1 }
    );
    let choices = LanMessage::player_choices("Host", b"R-2,6,-2,-2").unwrap();
    assert_eq!(
        choices.payload(),
        LanPayload::PlayerChoices {
            text: b"R-2,6,-2,-2".as_slice()
        }
    );
    assert_eq!(&choices.as_bytes()[447..], &[0; 8]);
}
