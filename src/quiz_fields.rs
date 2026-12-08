//! Standard lead fields, recognised by name — so "Email" is never hand-wired twice.
//!
//! WHY (David 2026-12-07): when a business puts a gate in front of a quiz, the common fields are
//! always the same five. The app knows them. A field is either one of these (mapped automatically,
//! whatever the label says) or a custom field that a human must map — and "map it to nothing on
//! purpose" is itself a mapping, so an unmapped custom field can never slip through silently.
//!
//! The list is code on purpose: these are the columns `contacts` actually has. A field the contacts
//! table cannot hold is, by definition, custom.

/// (contact column, the labels a human would type, additional aliases)
pub const STANDARD: &[(&str, &[&str])] = &[
    (
        "first_name",
        &[
            "first name",
            "firstname",
            "first",
            "given name",
            "name",
            "your name",
            "full name",
        ],
    ),
    (
        "last_name",
        &["last name", "lastname", "last", "surname", "family name"],
    ),
    (
        "email",
        &["email", "e-mail", "email address", "your email", "mail"],
    ),
    (
        "phone",
        &[
            "phone",
            "phone number",
            "mobile",
            "cell",
            "cellphone",
            "tel",
            "telephone",
            "whatsapp",
        ],
    ),
    (
        "business_name",
        &[
            "business",
            "business name",
            "company",
            "company name",
            "organisation",
            "organization",
        ],
    ),
];

/// The contact column this field maps to, if the app recognises it.
///
/// Matching is deliberate about order: an explicit `map_to` always wins, then the field's own `key`,
/// then its visible `label`. Normalised to lowercase with punctuation collapsed to spaces, so
/// "Phone Number*" and "phone_number" and "Phone" all land on `phone`.
pub fn classify(
    map_to: Option<&str>,
    key: Option<&str>,
    label: Option<&str>,
) -> Option<&'static str> {
    if let Some(explicit) = map_to {
        let explicit = normalise(explicit);
        if let Some(found) = lookup(&explicit) {
            return Some(found);
        }
        // An explicit target that is not a contact column is a custom mapping: the caller stores it,
        // but nothing here claims it.
        return None;
    }
    if let Some(found) = key.and_then(|k| lookup(&normalise(k))) {
        return Some(found);
    }
    label.and_then(|l| lookup(&normalise(l)))
}

fn lookup(norm: &str) -> Option<&'static str> {
    for (column, aliases) in STANDARD {
        if *column == norm || aliases.iter().any(|a| normalise(a) == norm) {
            return Some(column);
        }
    }
    None
}

/// Lowercase, punctuation to spaces, single-spaced — the shape every comparison uses.
fn normalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for c in ch.to_lowercase() {
                out.push(c);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Every standard field, for the console to show as "these map themselves".
pub fn standard_fields() -> serde_json::Value {
    serde_json::json!(STANDARD
        .iter()
        .map(|(column, aliases)| serde_json::json!({
            "field": column,
            "auto_maps_from": aliases,
        }))
        .collect::<Vec<_>>())
}

/// The ONE phone refusal sentence, verbatim from the fleet lead-capture contract (§2).
///
/// Every app that captures a lead answers a bad phone with these exact words — a visitor must not
/// see an app-specific variant. The contract document is the constant; this string copies it byte
/// for byte (kanban t_639d6a79: this file used to answer two different sentences here, and it is
/// the contract's named reference implementation, so the drift spread from this file).
pub const PHONE_REFUSAL: &str =
    "Please enter a phone number — a phone number can only contain digits.";

/// What kind of keyboard and what kind of check a field gets.
///
/// A phone box must not accept letters and an email box must not accept a half-typed address — the
/// browser should help, and the server must still refuse, because a browser can be bypassed. The
/// browser side is a convenience; this is the rule.
pub fn kind_for(column: Option<&str>) -> &'static str {
    match column {
        Some("email") => "email",
        Some("phone") => "phone",
        Some("first_name") | Some("last_name") | Some("business_name") => "text",
        _ => "text",
    }
}

/// Validate one captured value against its kind. Returns the sentence to show the visitor.
pub fn validate_value(kind: &str, value: &str) -> Result<(), String> {
    let v = value.trim();
    match kind {
        "email" => {
            // Deliberately simple and strict: one @, something on both sides, a dot in the domain,
            // no spaces. Catch the common mistake, do not attempt RFC 5322.
            let parts: Vec<&str> = v.split('@').collect();
            let ok = parts.len() == 2
                && !parts[0].is_empty()
                && parts[1].contains('.')
                && !parts[1].starts_with('.')
                && !parts[1].ends_with('.')
                && !v.contains(' ')
                && v.len() <= 254;
            if ok {
                Ok(())
            } else {
                Err("Please enter an email address like name@example.com.".into())
            }
        }
        "phone" => {
            // Digits, with the punctuation a person actually types. Letters are refused here, which
            // is the difference between a phone box and a text box. EVERY refusal — letter, symbol,
            // too short — answers the fleet's one sentence (contract §2), never a per-case variant.
            let digits = v.chars().filter(|c| c.is_ascii_digit()).count();
            let only_allowed = v
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '(' | ')' | '.' | '+'));
            if only_allowed && (7..=15).contains(&digits) {
                Ok(())
            } else {
                Err(PHONE_REFUSAL.into())
            }
        }
        _ => {
            if v.is_empty() {
                Ok(())
            } else if v.len() > 200 {
                Err("That is longer than 200 characters.".into())
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phone_refusal_answers_the_one_contract_sentence() {
        // Letters, other symbols and too-short numbers all answer the SAME sentence — the fleet
        // constant from /opt/swift/docs/lead-capture-contract.md §2, byte for byte. A per-case
        // variant here is exactly the drift this test now prevents (kanban t_639d6a79).
        for bad in [
            "555 CALLME",
            "+1 (813) 555-01a7",
            "abc",
            "12345",
            "555#1234",
            "",
        ] {
            assert_eq!(
                validate_value("phone", bad),
                Err(PHONE_REFUSAL.to_string()),
                "phone {bad:?} must answer the contract sentence"
            );
        }
        assert_eq!(
            PHONE_REFUSAL,
            "Please enter a phone number — a phone number can only contain digits."
        );
    }

    #[test]
    fn a_real_phone_number_is_accepted() {
        for good in ["+1 (813) 555-0197", "813.555.0197", "+44 20 7946 0958"] {
            assert_eq!(validate_value("phone", good), Ok(()), "phone {good:?}");
        }
    }

    #[test]
    fn recognises_the_common_labels_however_they_are_typed() {
        assert_eq!(classify(None, None, Some("Email Address")), Some("email"));
        assert_eq!(classify(None, Some("phone_number"), None), Some("phone"));
        assert_eq!(classify(None, None, Some("Mobile *")), Some("phone"));
        assert_eq!(classify(None, None, Some("Full Name")), Some("first_name"));
        assert_eq!(classify(None, None, Some("Company")), Some("business_name"));
    }

    #[test]
    fn a_custom_field_is_not_guessed() {
        assert_eq!(classify(None, None, Some("What is your goal?")), None);
        assert_eq!(classify(None, None, Some("Shirt size")), None);
    }

    #[test]
    fn an_explicit_mapping_wins_and_unknown_targets_are_custom() {
        assert_eq!(
            classify(
                Some("email"),
                Some("contact_pref"),
                Some("How can we reach you?")
            ),
            Some("email")
        );
        assert_eq!(
            classify(Some("shirt_size"), Some("size"), Some("Size")),
            None
        );
    }
}
