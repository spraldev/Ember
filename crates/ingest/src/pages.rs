//! paged feature services
//! joins pages and drops repeats but refuses silent truncation

use lco_core::{LcoError, Result};
use serde_json::Value;
use std::collections::BTreeMap;

fn object_id(f: &Value) -> Option<i64> {
    let p = f.get("properties").or_else(|| f.get("attributes"))?;
    p.get("OBJECTID").and_then(Value::as_i64).or_else(|| f.get("id").and_then(Value::as_i64))
}

/// merge pages by object id
/// expected is the count the server reported for the same query
pub fn merge(pages: &[Value], expected: usize) -> Result<Vec<Value>> {
    let mut out: BTreeMap<i64, &Value> = BTreeMap::new();
    for p in pages {
        let features = p.get("features").and_then(Value::as_array).ok_or_else(|| LcoError::corrupt("page without features"))?;
        for f in features {
            let id = object_id(f).ok_or_else(|| LcoError::corrupt("feature without object ID"))?;
            if out.insert(id, f).is_some_and(|old| old != f) {
                return Err(LcoError::corrupt(format!("object {id} differs between pages")));
            }
        }
    }

    let cut = pages.last().is_some_and(|p| {
        let more = |v: &Value| v.get("exceededTransferLimit").and_then(Value::as_bool).unwrap_or(false);
        more(p) || p.get("properties").is_some_and(more)
    });
    if cut || out.len() != expected {
        return Err(LcoError::corrupt(format!(
            "download incomplete: {} of {expected} features{}",
            out.len(),
            if cut { ", last page was cut off" } else { "" }
        )));
    }
    Ok(out.into_values().cloned().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn page(ids: &[i64], cut: bool) -> Value {
        json!({"features": ids.iter().map(|i| json!({"properties": {"OBJECTID": i}})).collect::<Vec<_>>(), "exceededTransferLimit": cut})
    }
    #[test]
    fn t02_22_duplicate_page_ids_are_deduplicated() {
        let m = merge(&[page(&[1, 2, 3], true), page(&[3, 4], false)], 4).unwrap();
        assert_eq!(m.len(), 4);
        let mut odd = page(&[3], false);
        odd["features"][0]["properties"]["x"] = json!(9);
        assert!(merge(&[page(&[3], true), odd], 1).is_err());
    }
    #[test]
    fn t02_23_truncated_pagination_is_detected() {
        assert!(merge(&[page(&[1, 2], true)], 2).is_err());
        assert!(merge(&[page(&[1, 2], false)], 3).is_err());
    }
}
