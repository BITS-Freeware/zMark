//! `Name` (decision 0068): a static name and a shared one with the same
//! text are the same name everywhere a name is compared, ordered,
//! hashed or read.

use std::collections::{BTreeSet, HashSet};

use zmark_core::extension::Name;

#[test]
fn static_and_shared_names_with_the_same_text_agree() {
    let fixed = Name::from_static("cell");
    let shared = Name::from(String::from("cell"));
    assert_eq!(fixed, shared);
    assert_eq!(fixed.as_str(), "cell");
    assert_eq!(&*shared, "cell");
    assert_eq!(AsRef::<str>::as_ref(&shared), "cell");
    assert_eq!(format!("{fixed} {shared:?}"), "cell \"cell\"");
    assert_eq!(String::from(shared.clone()), "cell");
    assert!(fixed == "cell" && "cell" == fixed && fixed == *"cell");
    let owned = String::from("cell");
    assert!(shared == owned && owned == shared);
    // Every way to compare tells different names apart too.
    let other = String::from("cells");
    assert!(fixed != "cells" && "cells" != fixed && fixed != *"cells");
    assert!(*"cell" == fixed && *"cells" != fixed);
    assert!(shared != other && other != shared);
    let hashed: HashSet<Name> = [fixed.clone(), shared.clone()].into_iter().collect();
    assert_eq!(hashed.len(), 1);
    assert!(hashed.contains("cell"));
    let ordered: BTreeSet<Name> = [Name::from("row"), fixed, Name::from_static("align")]
        .into_iter()
        .collect();
    let texts: Vec<&str> = ordered.iter().map(Name::as_str).collect();
    assert_eq!(texts, ["align", "cell", "row"]);
    assert_ne!(Name::from("cell"), Name::from_static("cells"));
}

#[test]
fn a_shared_name_is_shared_by_its_copies() {
    let name = Name::from("footnote_reference");
    let copy = name.clone();
    assert_eq!(name.as_str().as_ptr(), copy.as_str().as_ptr());
    let fixed = Name::from_static("footnote_reference");
    assert_eq!(fixed.clone().as_str().as_ptr(), fixed.as_str().as_ptr());
}
