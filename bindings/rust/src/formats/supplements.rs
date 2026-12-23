//! EAN-2/EAN-5 supplements for the `read` and `require` policies.
//!
//! Supplements concern retail reads only. The scan itself runs exactly as with the
//! `ignore` policy, so every other format reads the same with or without them; this
//! stage then reads the supplement beside every EAN/UPC result from grayscale
//! profiles across the decoded symbol (`barcode_multiformat::addon_profile`) and,
//! under `require`, withholds retail results without one.

use super::{EanAddOnPolicy, LOW};
use crate::{Image, ScanOptions};
use barcode_multiformat::numeric::f64_f32;
use scanner_types::{EngineScan, UndecodedRegion};
use serde_json::{Value, json};

/// Grayscale profiles across an EAN/UPC result on which the supplement reader looks for a
/// supplement; two must agree. The extra profiles cross supplements that only part of the
/// symbol height shows sharply.
const SUPPLEMENT_PROFILES: usize = if LOW { 3 } else { 5 };

fn is_retail(format: &str) -> bool {
    matches!(format, "EAN13" | "UPCA" | "EAN8" | "UPCE")
}

/// Attach supplements to the retail results of `scan`, a multiple-result scan under
/// the `ignore` policy, then apply `policy` and the caller's single-result option.
pub(super) fn apply(
    image: Image<'_>,
    options: ScanOptions,
    policy: EanAddOnPolicy,
    scan: &mut EngineScan,
) {
    let start = crate::timer::Timer::start();
    let pixel =
        |x: usize, y: usize| f64_f32(image.fixed_luminance(y * image.stride + x * image.channels));
    // `ignore` only reaches here for a composite selection, for the rest below.
    let attach = policy != EanAddOnPolicy::Ignore;
    for barcode in scan.barcodes.iter_mut().filter(|_| attach) {
        if is_retail(barcode.format.as_str()) {
            barcode.ean_add_on = barcode_multiformat::addon_profile::read(
                pixel,
                image.width,
                image.height,
                &barcode.polygon.map(|point| point.map(f64_f32)),
                barcode.format.as_str(),
                &barcode.text,
                SUPPLEMENT_PROFILES,
            );
        }
    }
    let mut withheld = Vec::new();
    if policy == EanAddOnPolicy::Require {
        scan.barcodes.retain(|barcode| {
            let keep = !is_retail(barcode.format.as_str()) || barcode.ean_add_on.is_some();
            if !keep {
                withheld.push((barcode.format, barcode.polygon));
            }
            keep
        });
    }
    if options.include_regions {
        scan.undecoded.extend(
            withheld
                .into_iter()
                .map(|(format, polygon)| UndecodedRegion {
                    format: Some(format),
                    polygon,
                }),
        );
    }
    if let Some(raw) = &mut scan.diagnostics {
        update_diagnostics(
            raw,
            scan.barcodes.as_slice(),
            start.elapsed().as_secs_f64() * 1000.0,
        );
    }
}

/// Mirror the supplements and the kept results in the raw diagnostics.
fn update_diagnostics(raw: &mut Value, barcodes: &[scanner_types::Barcode], elapsed_ms: f64) {
    if let Some(reads) = raw["scan"]["barcodes"].as_array_mut() {
        let mut kept = Vec::new();
        let mut used = vec![false; barcodes.len()];
        for read in reads.drain(..) {
            let polygon = <crate::Quad as serde::Deserialize>::deserialize(&read["polygon"]).ok();
            let found = barcodes.iter().enumerate().position(|(i, b)| {
                !used[i]
                    && read["format"].as_str() == Some(b.format.as_str())
                    && read["text"].as_str() == Some(b.text.as_str())
                    && polygon.as_ref() == Some(&b.polygon)
            });
            if let Some(i) = found {
                used[i] = true;
                let mut read = read;
                if let Some(object) = read.as_object_mut() {
                    match &barcodes[i].ean_add_on {
                        Some(addon) => object.insert("eanAddOn".into(), json!(addon)),
                        None => object.remove("eanAddOn"),
                    };
                }
                kept.push(read);
            }
        }
        for (rank, read) in kept.iter_mut().enumerate() {
            if read.get("rank").is_some() {
                read["rank"] = json!(rank + 1);
            }
        }
        *reads = kept;
    }
    if let Some(total) = raw["elapsedMs"].as_f64() {
        raw["elapsedMs"] = json!(total + elapsed_ms);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn retained_supplement_diagnostics_follow_the_physical_copy() {
        let first = serde_json::json!({
            "format": "EAN13", "text": "4006381333931", "support": 3,
            "rank": 1, "polygon": [[10, 10], [105, 10], [105, 35], [10, 35]]
        });
        let mut second = first.clone();
        second["rank"] = serde_json::json!(2);
        second["polygon"] = serde_json::json!([[10, 50], [105, 50], [105, 75], [10, 75]]);
        let mut retained: scanner_types::Barcode =
            serde_json::from_value(second.clone()).expect("valid second copy");
        retained.ean_add_on = Some("05".to_owned());
        let mut raw = serde_json::json!({"scan": {"barcodes": [first, second]}});
        super::update_diagnostics(&mut raw, &[retained], 0.);
        let reads = raw["scan"]["barcodes"].as_array().expect("barcode list");
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0]["polygon"], second["polygon"]);
        assert_eq!(reads[0]["eanAddOn"], "05");
        assert_eq!(reads[0]["rank"], 1);
    }
}
