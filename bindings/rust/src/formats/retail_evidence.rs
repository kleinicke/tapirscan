//! Keep source-verified retail reads and their diagnostic records in the same order.
use super::Error;
use scanner_types::{Barcode, EngineScan, Format, UndecodedRegion};

pub(super) fn long_digits(read: &Barcode) -> Option<[u8; 13]> {
    let length = match read.format {
        Format::Ean13 => 13,
        Format::Upca => 12,
        _ => return None,
    };
    let bytes = read.text.as_bytes();
    if bytes.len() != length || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut digits = [0; 13];
    for (out, byte) in digits[13 - length..].iter_mut().zip(bytes) {
        *out = byte - b'0';
    }
    Some(digits)
}

pub(super) fn retain_verified(
    scan: &mut EngineScan,
    include_regions: bool,
    mut accepts: impl FnMut(&Barcode) -> Result<bool, Error>,
) -> Result<(), Error> {
    let mut rejected = Vec::new();
    for (i, read) in scan.barcodes.iter().enumerate() {
        if !accepts(read)? {
            rejected.push(i);
        }
    }
    if rejected.is_empty() {
        return Ok(());
    }

    let mut raw = scan.diagnostics.as_mut().and_then(|raw| {
        raw["scan"]["unfinished"] = serde_json::json!(true);
        raw["scan"]["barcodes"].as_array_mut()
    });
    // typed_result created both lists from the same ordered observations. Remove
    // by index so equal values in different physical positions remain distinct.
    for i in rejected.into_iter().rev() {
        let read = scan.barcodes.remove(i);
        if include_regions {
            scan.undecoded.push(UndecodedRegion {
                format: Some(read.format),
                polygon: read.polygon,
            });
        }
        if let Some(reads) = raw.as_deref_mut() {
            reads.remove(i);
        }
    }
    if let Some(reads) = raw {
        for (i, read) in reads.iter_mut().enumerate() {
            if read.get("rank").is_some() {
                read["rank"] = serde_json::json!(i + 1);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn withholds_only_the_disputed_copy_and_renumbers_inspection() {
        let rejected = json!({"format":"UPCA","text":"012345678905","support":2,
            "rank":1,"polygon":[[0,0],[95,0],[95,40],[0,40]]});
        let retained = json!({"format":"UPCA","text":"012345678905","support":3,
            "rank":2,"polygon":[[150,0],[245,0],[245,40],[150,40]]});
        let mut scan = EngineScan {
            barcodes: serde_json::from_value(json!([rejected, retained])).unwrap(),
            undecoded: Vec::new(),
            diagnostics: Some(json!({"scan":{"barcodes":[rejected,retained]}})),
        };
        retain_verified(&mut scan, true, |b| Ok(b.support != 2)).unwrap();
        assert_eq!(scan.barcodes.len(), 1);
        assert_eq!(
            long_digits(&scan.barcodes[0]),
            Some([0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 5])
        );
        assert_eq!(scan.undecoded.len(), 1);
        let raw = scan.diagnostics.unwrap();
        assert_eq!(raw["scan"]["barcodes"][0]["polygon"], retained["polygon"]);
        assert_eq!(raw["scan"]["barcodes"][0]["rank"], 1);
    }
}
