//! Reading definition files, and the values they give.

use super::*;
use serde_json::json;

fn file() -> ZoneFile {
    let text = json!({"tx_id": "752", "rx_id": "652", "zones": {
        "A001": {"id": "Lamp", "name": "Lamp", "type": "bool", "form_type": "checkbox", "byte": 0},
        "A002": {"id": "Mode", "name": "Mode", "type": "hex", "form_type": "combobox", "byte": 0,
            "mask": "11111111", "params": [{"value": "0", "name": "Off"}, {"value": "0A", "name": "Ten"}]},
        "A003": {"id": "Capacity", "name": "Capacity", "type": "int", "form_type": "string", "byte": 0},
        "A004": {"id": "Flags", "name": "Flags", "type": "raw", "form_type": "multi", "params": [
            {"name": "High", "byte": 0, "mask": "00000001", "form_type": "checkbox", "available_logic": "active_high"},
            {"name": "Low", "byte": 0, "mask": "00000010", "form_type": "checkbox", "available_logic": "active_low"},
            {"name": "Threshold", "byte": 1, "mask": "0011111111111111", "type": "int", "form_type": "string"},
            {"name": "Broken", "byte": 0, "mask": "00110000", "form_type": "combobox",
                "params": [{"mask": "00000000", "name": "none"}, {"mask": "00000001", "name": "one"}]}
        ]},
        "A005": {"id": "Sensors", "name": "Sensors", "type": "raw", "form_type": "multi",
            "Parking": {"name": "Parking", "byte": 0, "form_type": "combobox", "mask": "00000011",
                "params": [{"name": "Absent", "mask": "0000000"}, {"name": "Rear", "mask": "00000001"}]}},
        "A006": {"id": "Blob", "name": "Blob", "type": "raw", "form_type": "string", "byte": 0},
        "A007": {"id": "Label", "name": "Label", "type": "string_ascii", "form_type": "string", "byte": 0},
        "A008": {"id": "Unit_Serial_Number", "name": "Number", "type": "raw", "form_type": "string", "byte": 0},
        "A009": {"id": "Driving_Lights", "name": "Driving lights", "type": "bool", "form_type": "checkbox", "byte": 0},
        "F190": {"id": "Something", "name": "Something", "type": "raw", "form_type": "string", "byte": 0}
    }});
    parse_zone_file(&text.to_string()).unwrap()
}

fn values(did: u16, data: &[u8]) -> Vec<Option<Value>> {
    let file = file();
    let zone = file.zones.get(&did).expect("zone in fixture");
    zone.decode(data)
        .into_iter()
        .map(|d| {
            assert_eq!(d.decoded.is_none(), d.reason.is_some(), "{d:?}");
            d.decoded
        })
        .collect()
}

#[test]
fn checkbox_and_combobox() {
    assert_eq!(values(0xA001, &[0x01]), [Some(json!(true))]);
    assert_eq!(values(0xA001, &[0x00]), [Some(json!(false))]);
    assert_eq!(values(0xA001, &[0x05]), [None]);
    assert_eq!(values(0xA002, &[0x0A]), [Some(json!("Ten"))]);
    assert_eq!(values(0xA002, &[0x00]), [Some(json!("Off"))]);
    assert_eq!(values(0xA002, &[0x03]), [None]);
    assert_eq!(values(0xA002, &[]), [None]);
    assert_eq!(values(0xA005, &[0xFD]), [Some(json!("Rear"))]);
    assert_eq!(values(0xA005, &[0x02]), [None]);
}

#[test]
fn numbers_and_nested_fields() {
    assert_eq!(values(0xA003, &[0x32]), [Some(json!(50))]);
    assert_eq!(values(0xA003, &[0x01, 0x00]), [Some(json!(256))]);
    assert_eq!(values(0xA003, &[0; 9]), [None]);
    let flags = values(0xA004, &[0x01, 0xC1, 0x02]);
    assert_eq!(
        flags,
        [
            Some(json!(true)),
            Some(json!(true)),
            Some(json!(258)),
            Some(json!("none"))
        ]
    );
    assert_eq!(values(0xA004, &[0x11, 0, 0])[3], None);
    // too short for the third field: only that one is unknown
    assert_eq!(
        values(0xA004, &[0x02])[..3],
        [Some(json!(false)), Some(json!(false)), None]
    );
}

#[test]
fn a_field_may_list_several_zone_lengths() {
    let text = json!({"zones": {"A00A": {"name": "Flag", "byte": 1, "type": "bool",
        "mask": "00000001", "available_logic": "active_high",
        "form_type": "checkbox", "zoneLength": [3, 4]}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    let read = |data: &[u8]| file.zones[&0xA00A].decode(data).remove(0).decoded;
    assert_eq!(read(&[0, 1, 0]), Some(json!(true)));
    assert_eq!(read(&[0, 1, 0, 0]), Some(json!(true)));
    assert_eq!(read(&[0, 1]), None);
    assert_eq!(read(&[0, 1, 0, 0, 0]), None);
}

#[test]
fn one_zone_with_two_layouts_reads_only_the_matching_one() {
    let limit = |byte: u8, mask: &str, lengths: Value| {
        json!({"name": "Limit", "byte": byte, "mask": mask, "form_type": "checkbox",
            "available_logic": "active_high", "zoneLength": lengths})
    };
    let text = json!({"zones": {"A00A": {"name": "Electric", "type": "raw", "form_type": "multi",
        "params": [limit(0, "00100000", json!([1, 2])), limit(1, "00000001", json!(4))]}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    let read = |data: &[u8]| -> Vec<Option<Value>> {
        let fields = file.zones[&0xA00A].decode(data);
        fields.into_iter().map(|f| f.decoded).collect()
    };
    // In the four byte layout, byte 0 means something else.
    assert_eq!(read(&[0x20, 0, 0, 0]), [None, Some(json!(false))]);
    assert_eq!(read(&[0x20, 0]), [Some(json!(true)), None]);
    assert_eq!(read(&[0x20, 0, 0]), [None, None]);
}

#[test]
fn hostile_masks_decode_to_nothing() {
    for mask in ["0".repeat(72), "0".repeat(8), "1".repeat(65), String::new()] {
        let text = json!({"zones": {"A00A": {"name": "x", "byte": 0, "form_type": "combobox",
            "mask": mask, "params": []}}});
        let file = parse_zone_file(&text.to_string()).unwrap();
        assert_eq!(file.zones[&0xA00A].decode(&[0; 9])[0].decoded, None);
    }
}

#[test]
fn damaged_files_are_refused() {
    assert!(parse_zone_file(r#"{"zones": {"A001": null}}"#).is_err());
    assert!(parse_zone_file(r#"{"zones": {"A001": {}, "a001": {}}}"#).is_err());
    assert!(parse_zone_file(r#"{"zones": {"A001": {}, "A001": {}}}"#).is_err());
    assert!(parse_zone_file(r#"{"zones": {"ATZ\r": {}}}"#).is_err());
    let many: Vec<String> = (0..MAX_ZONES + 1)
        .map(|i| format!("\"{i:04X}\": {{}}"))
        .collect();
    let many = format!("{{\"zones\": {{{}}}}}", many.join(","));
    assert!(parse_zone_file(&many).is_err_and(|e| e.contains("zones")));
    let large = " ".repeat(MAX_FILE_BYTES as usize + 1);
    assert!(parse_zone_file(&large).is_err_and(|e| e.contains("large")));
}

#[test]
fn control_characters_in_names_are_escaped() {
    let text = json!({"zones": {"A001": {"name": "a\nsource: vehicle\u{1b}[2J\u{202e}"}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    let name = &file.zones[&0xA001].name;
    assert!(
        name.chars().all(|c| !c.is_control() && c != '\u{202e}'),
        "{name}"
    );
}

#[test]
fn identity_words_survive_spelling() {
    for name in [
        "UnitSerialNumber",
        "unit-serial",
        "VINCode",
        "vin2",
        "SIMImsi",
        "IMEI",
    ] {
        assert!(has_identity_word(name), "{name}");
    }
    for name in ["Driving lights", "Pinion", "Machine", "Vintage"] {
        assert!(!has_identity_word(name), "{name}");
    }
    assert!(is_identification(0xF180) && is_identification(0xF19F));
    assert!(!is_identification(0xF1A0) && !is_identification(0xF17F));
}

#[test]
fn compact_identity_names() {
    for name in [
        "unitserialnumber",
        "UNITSERIALNUMBER",
        "ecuvin",
        "vincode",
        "moduleimei",
    ] {
        assert!(has_identity_word(name), "{name}");
    }
}

#[test]
fn text_and_raw() {
    assert_eq!(values(0xA007, b"AB 12\0\0"), [Some(json!("AB 12"))]);
    assert_eq!(values(0xA007, &[0x01, 0x41]), [None]);
    assert_eq!(values(0xA006, &[0x01]), [None]);
}

#[test]
fn identity_zones() {
    let file = file();
    for (did, identity) in [
        (0xA001, false),
        (0xA006, false),
        (0xA007, true),
        (0xA008, true),
        (0xA009, false),
        (0xF190, true),
    ] {
        assert_eq!(
            file.zones[&did].looks_like_identity(did),
            identity,
            "{did:04X}"
        );
    }
    assert!(data_looks_like_identity(b"\x01TEST0000000000001"));
    assert!(!data_looks_like_identity(b"TEST-0000-0000-0001"));
    assert!(!data_looks_like_identity(&[0x30; 16]));
}

/// One field, written as in a definition file, read against `data`.
fn read_one(field: Value, data: &[u8]) -> Result<Value, String> {
    let text = json!({"zones": {"A100": field}}).to_string();
    let file = parse_zone_file(&text).unwrap();
    let decoded = file.zones[&0xA100].decode(data).remove(0);
    decoded.decoded.ok_or_else(|| decoded.reason.unwrap())
}

/// A field of form "string", with more keys merged in.
fn string(mut keys: Value) -> Value {
    keys["name"] = json!("x");
    keys["form_type"] = json!("string");
    keys
}

#[test]
fn masked_numbers_are_shifted() {
    let field = |kind: Value| {
        let mut field = string(json!({"byte": 1, "mask": "0000111111110000"}));
        if !kind.is_null() {
            field["type"] = kind;
        }
        field
    };
    for kind in [json!(null), json!("raw"), json!("hex"), json!("int")] {
        assert_eq!(read_one(field(kind), &[0, 0xFA, 0xB7]), Ok(json!(0xAB)));
    }
    // The width comes from the highest bit of the mask, as in the original.
    let narrow = string(json!({"byte": 0, "mask": "0000000000001111"}));
    assert_eq!(read_one(narrow, &[0x0C]), Ok(json!(12)));
}

#[test]
fn mileage_is_a_tenth() {
    let whole = string(json!({"byte": 0, "type": "mileage"}));
    assert_eq!(read_one(whole, &[0x00, 0x30, 0x39]), Ok(json!(1234.5)));
    let part = string(json!({"byte": 1, "type": "mileage", "mask": "111111111111111111111111"}));
    assert_eq!(read_one(part, &[9, 0x00, 0x30, 0x39]), Ok(json!(1234.5)));
}

#[test]
fn byte_ranges_give_hex_text_or_a_date() {
    let range =
        |kind: &str, length: u32| string(json!({"byte": 1, "byte_range": length, "type": kind}));
    assert_eq!(
        read_one(range("raw", 2), &[9, 0x0A, 0xBC, 9]),
        Ok(json!("0ABC"))
    );
    assert_eq!(read_one(range("zi_sup", 1), &[9, 0x03]), Ok(json!("03")));
    assert_eq!(
        read_one(range("zi_cal", 3), &[9, 1, 2, 3]),
        Ok(json!("9601020380"))
    );
    assert_eq!(
        read_one(range("string_ascii", 4), b"_AB  _"),
        Ok(json!("AB"))
    );
    let mut padded = range("string_ascii", 4);
    padded["padding_byte"] = json!("2D");
    assert_eq!(read_one(padded, b"_AB--"), Ok(json!("AB")));
    assert!(read_one(range("raw", 2), &[9, 1]).is_err());
    assert!(read_one(range("strange", 1), &[9, 1]).is_err());
    let mut masked = range("raw", 1);
    masked["mask"] = json!("11111111");
    assert!(read_one(masked, &[9, 1]).is_err());
}

#[test]
fn a_date_that_can_be_read_two_ways_is_not_shown() {
    let date = |data: &[u8]| read_one(string(json!({"type": "string_date"})), data);
    // only as numbers: 30 October 2020
    assert_eq!(date(&[0x1E, 0x0A, 0x14]), Ok(json!("30.10.20")));
    // only as decimal digits
    assert_eq!(date(&[0x14, 0x03, 0x99]), Ok(json!("14.03.99")));
    // the same either way
    assert_eq!(date(&[0x05, 0x06, 0x07]), Ok(json!("05.06.07")));
    // 18.03.25 or 12.03.19
    assert!(date(&[0x12, 0x03, 0x19]).is_err_and(|e| e.contains("two ways")));
    assert!(date(&[0xFF, 0xFF, 0xFF]).is_err());
    assert!(date(&[1, 2]).is_err());
}

#[test]
fn scale_offset_and_sign_are_applied() {
    let scaled = |signed: bool| {
        string(json!({"byte": 0, "mask": "1111111111111111", "type": "raw",
            "scale": 0.01, "offset": -180, "decimals": 2, "min": 0, "max": 1, "signed": signed}))
    };
    assert_eq!(read_one(scaled(false), &[0x46, 0x50]), Ok(json!(0.0)));
    assert_eq!(read_one(scaled(false), &[0x00, 0x07]), Ok(json!(-179.93)));
    assert_eq!(read_one(scaled(true), &[0xFF, 0xFF]), Ok(json!(-180.01)));
    let signed = string(json!({"mask": "00111100", "signed": true}));
    assert_eq!(read_one(signed, &[0b0011_1000]), Ok(json!(-2)));
}

#[test]
fn what_cannot_be_applied_is_refused() {
    for keys in [
        json!({"mask": "11111111", "scale": 0}),
        json!({"mask": "11111111", "scale": "2"}),
        json!({"mask": "11111111", "offset": 4}),
        json!({"mask": "11111111", "decimals": 1}),
        json!({"scale": 2}),
        json!({"signed": true}),
        json!({"mask": "1".repeat(128), "signed": true}),
        json!({"mask": "10100000", "signed": true}),
        json!({"mask": "11111111", "scale": 2, "type": "mileage"}),
        json!({"byte": 1, "type": "int"}),
    ] {
        assert!(read_one(string(keys.clone()), &[1, 1]).is_err(), "{keys}");
    }
    let choice = json!({"name": "x", "form_type": "combobox", "mask": "11111111",
        "scale": 2, "params": [{"value": "01", "name": "One"}]});
    assert!(read_one(choice, &[1]).is_err());
}

#[test]
fn an_unknown_key_stops_its_field_only() {
    for key in ["numeric", "unit", "multiplier"] {
        let mut field = string(json!({"mask": "11111111"}));
        field[key] = json!("1");
        assert!(
            read_one(field, &[1]).is_err_and(|e| e.contains(key)),
            "{key}"
        );
    }
    let text = json!({"zones": {"A100": {"name": "x", "form_type": "multi", "params": [
        {"name": "a", "form_type": "string", "mask": "11111111", "gain": 2},
        {"name": "b", "form_type": "string", "mask": "11111111", "comment": "", "id": "b"}
    ]}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    let fields = file.zones[&0xA100].decode(&[7]);
    assert_eq!(
        (&fields[0].decoded, &fields[1].decoded),
        (&None, &Some(json!(7)))
    );
}

#[test]
fn choices_may_come_from_a_shared_list() {
    let text = json!({"enums": {"sources": [{"mask": "00000001", "name": "Radio"}]},
    "zones": {
        "A100": {"name": "x", "form_type": "combobox", "mask": "11111111", "params_ref": "sources"},
        "A101": {"name": "y", "form_type": "combobox", "mask": "11111111", "params_ref": "missing"}
    }});
    let file = parse_zone_file(&text.to_string()).unwrap();
    assert_eq!(
        file.zones[&0xA100].decode(&[1])[0].decoded,
        Some(json!("Radio"))
    );
    let missing = file.zones[&0xA101].decode(&[1]).remove(0);
    assert!(missing.reason.unwrap().contains("list"));
}

#[test]
fn a_checkbox_of_type_raw_with_a_mask() {
    let field = json!({"name": "x", "form_type": "checkbox", "type": "raw", "byte": 1,
        "mask": "00000100", "available_logic": "active_high"});
    assert_eq!(read_one(field.clone(), &[0, 4]), Ok(json!(true)));
    assert_eq!(read_one(field, &[4, 0]), Ok(json!(false)));
    // The original reads one byte: a wider mask would mean something else there.
    let wide = json!({"name": "x", "form_type": "checkbox", "mask": "0000000100000000",
        "available_logic": "active_high"});
    assert!(read_one(wide, &[1, 0]).is_err());
}

#[test]
fn choices_under_a_partial_mask_are_compared_in_place() {
    let choice = |mask: &str, params: Value| json!({"name": "x", "form_type": "combobox", "mask": mask, "params": params});
    let in_place = choice(
        "00001100",
        json!([
        {"value": "0", "name": "Off"}, {"value": "4", "name": "Low"}, {"value": "08", "name": "High"}]),
    );
    assert_eq!(read_one(in_place.clone(), &[0xF7]), Ok(json!("Low")));
    assert_eq!(read_one(in_place, &[0x08]), Ok(json!("High")));
    // Numbered from the field's lowest bit: only zero means the same either way.
    let shifted = choice(
        "00000110",
        json!([
        {"value": "0", "name": "A"}, {"value": "1", "name": "B"}, {"value": "2", "name": "C"}]),
    );
    assert_eq!(read_one(shifted.clone(), &[0x00]), Ok(json!("A")));
    assert!(read_one(shifted, &[0x02]).is_err());
}

#[test]
fn an_impossible_choice_does_not_hide_the_others() {
    let field = json!({"name": "x", "form_type": "combobox", "mask": "00110000", "params": [
        {"mask": "00010000", "name": "One"}, {"mask": "11000000", "name": "Outside"},
        {"name": "No value"}, {"value": "zz", "name": "Not hex"}]});
    assert_eq!(read_one(field, &[0x10]), Ok(json!("One")));
}

#[test]
fn included_zones_replace_those_of_the_file() {
    let text = json!({"include_zone_object": "./data/Ident.json", "enums": {
            "e": [{"mask": "00000001", "name": "One"}]},
        "zones": {"F080": {"name": "Unknown zone"}, "A100": {"name": "kept"}}});
    let mut file = parse_zone_file(&text.to_string()).unwrap();
    assert_eq!(file.include.as_deref(), Some("./data/Ident.json"));
    let included = json!({
        "F080": {"name": "ZA Zone", "form_type": "combobox", "mask": "11111111", "params_ref": "e"}});
    file.add_included(&included.to_string()).unwrap();
    assert_eq!(file.zones[&0xF080].name, "ZA Zone");
    assert_eq!(
        file.zones[&0xF080].decode(&[1])[0].decoded,
        Some(json!("One"))
    );
    assert_eq!(file.zones.len(), 2);
    assert!(file.add_included("[]").is_err());
}

#[test]
fn a_scaled_value_that_is_no_number_has_a_reason() {
    let text = json!({"zones": {"A001": {"name": "Big", "form_type": "string", "byte": 0,
        "mask": "11111111", "scale": 1e308}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    let decoded = file.zones[&0xA001].decode(&[200]).remove(0);
    assert_eq!(decoded.decoded, None);
    assert!(decoded.reason.unwrap().contains("too large"));
}

/// A small file could otherwise use up the memory of the computer.
#[test]
fn a_file_with_absurd_numbers_of_fields_or_choices_is_not_decoded() {
    let field = json!({"form_type": "checkbox", "byte": 0});
    let many = json!({"zones": {"A001": {"form_type": "multi",
        "params": vec![field; 10_001]}}});
    let error = parse_zone_file(&many.to_string()).unwrap_err();
    assert!(error.contains("fields"), "{error}");

    let choice = json!({"value": "0", "name": "Off"});
    let long = json!({
        "enums": {"all": vec![choice.clone(); 1_001], "few": [choice]},
        "zones": {"A001": {"form_type": "multi", "params": [
            {"form_type": "combobox", "byte": 0, "mask": "1", "params_ref": "all"},
            {"form_type": "combobox", "byte": 0, "mask": "1", "params_ref": "few"},
            {"form_type": "combobox", "byte": 0, "mask": "1", "params_ref": "none"},
        ]}}
    });
    let file = parse_zone_file(&long.to_string()).unwrap();
    let decoded = file.zones[&0xA001].decode(&[0]);
    assert!(decoded[0].reason.as_ref().unwrap().contains("too long"));
    assert_eq!(decoded[1].decoded, Some(json!("Off")));
    assert!(decoded[2].reason.as_ref().unwrap().contains("missing"));
}

#[test]
fn the_record_of_who_coded_a_unit_is_identity() {
    let text = json!({"zones": {
        "2901": {"name": "Secure Traceability Value", "form_type": "string", "byte": 0}}});
    let file = parse_zone_file(&text.to_string()).unwrap();
    assert!(file.zones[&0x2901].looks_like_identity(0x2901));
    let psa = crate::knowledge::load("psa-aee2010").unwrap();
    for module in ["bsi", "ivi"] {
        assert!(psa.module(module).unwrap().marks_identity(0x2901));
    }
}
