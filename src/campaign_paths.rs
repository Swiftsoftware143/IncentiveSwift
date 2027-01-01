//! ONE map from a mechanic to its public short address (David, 2027-01-01).
//!
//! Every mechanic a customer plays has a one-letter folder on their workspace address:
//!
//! | folder | mechanic             | page                                  |
//! |--------|----------------------|---------------------------------------|
//! | `/q/`  | `quiz`               | the quiz player                       |
//! | `/w/`  | `spin_wheel`         | the spin wheel                        |
//! | `/c/`  | `scratch_card`       | the scratch card                      |
//! | `/r/`  | `raffle`             | the raffle                            |
//! | `/g/`  | `gallery`            | the judged-contest gallery            |
//! | `/p/`  | `poll`               | the poll                              |
//! | `/m/`  | `mystery`            | the mystery box                       |
//! | `/f/`  | `long_form_qualifier`| the long form / qualifier             |
//! | `/h/`  | `chat`               | the chat funnel                       |
//! | `/n/`  | `countdown`          | the countdown                         |
//! | `/e/`  | `score_reveal`       | the score reveal                      |
//!
//! This table is the ONLY place the mapping exists. The console's link, the share/copy link, the
//! CRM payload, the MCP tools, the redirects and the public pages all read it from here, so none
//! of them can disagree. A mechanic that is not in the table keeps the generic `/play/` player.
//!
//! Nothing here is hardcoded copy: the label is a registration name for the operator's reference,
//! the words a visitor reads still come from the campaign row.

use sqlx::PgPool;
use uuid::Uuid;

/// One row of the public path map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortPath {
    /// The single-letter folder (`q`, `w`, …).
    pub letter: &'static str,
    /// The campaign `type` this folder serves.
    pub mechanic: &'static str,
    /// The other spellings the same mechanic has been stored under.
    pub aliases: &'static [&'static str],
    /// Operator-facing name (used in the map listing on the console / API).
    pub label: &'static str,
}

/// The whole map, in the owner's order.
pub const SHORT_PATHS: &[ShortPath] = &[
    ShortPath {
        letter: "q",
        mechanic: "quiz",
        aliases: &[],
        label: "Quiz",
    },
    ShortPath {
        letter: "w",
        mechanic: "spin_wheel",
        aliases: &["spin"],
        label: "Spin wheel",
    },
    ShortPath {
        letter: "c",
        mechanic: "scratch_card",
        aliases: &["scratch"],
        label: "Scratch card",
    },
    ShortPath {
        letter: "r",
        mechanic: "raffle",
        aliases: &[],
        label: "Raffle",
    },
    ShortPath {
        letter: "g",
        mechanic: "gallery",
        aliases: &[],
        label: "Gallery / photo contest",
    },
    ShortPath {
        letter: "p",
        mechanic: "poll",
        aliases: &[],
        label: "Poll",
    },
    ShortPath {
        letter: "m",
        mechanic: "mystery",
        aliases: &[],
        label: "Mystery",
    },
    ShortPath {
        letter: "f",
        mechanic: "long_form_qualifier",
        aliases: &["form"],
        label: "Form / long qualifier",
    },
    ShortPath {
        letter: "h",
        mechanic: "chat",
        aliases: &["chat_funnel"],
        label: "Chat funnel",
    },
    ShortPath {
        letter: "n",
        mechanic: "countdown",
        aliases: &[],
        label: "Countdown",
    },
    ShortPath {
        letter: "e",
        mechanic: "score_reveal",
        aliases: &[],
        label: "Score reveal",
    },
];

/// The folder a mechanic is served under, if it has one.
pub fn letter_for(mechanic: &str) -> Option<&'static str> {
    let m = mechanic.trim().to_ascii_lowercase();
    SHORT_PATHS
        .iter()
        .find(|s| s.mechanic == m || s.aliases.iter().any(|a| *a == m))
        .map(|s| s.letter)
}

/// The mechanic a folder serves, if the folder is one of ours.
pub fn mechanic_for(letter: &str) -> Option<&'static str> {
    let l = letter.trim().trim_matches('/').to_ascii_lowercase();
    SHORT_PATHS
        .iter()
        .find(|s| s.letter == l)
        .map(|s| s.mechanic)
}

/// Whether a campaign of `mechanic` may be served under `letter`.
///
/// The gallery folder is a FEATURE of any campaign (a spin wheel can run a photo contest), so it
/// is accepted for every type; every other folder serves exactly its own mechanic.
pub fn serves(letter: &str, mechanic: &str) -> bool {
    let l = letter.trim().trim_matches('/').to_ascii_lowercase();
    if l == "g" {
        return true;
    }
    letter_for(mechanic) == Some(l.as_str())
}

/// The public path of one campaign: `/<letter>/<path>`, or `/play/<path>` for a mechanic with no
/// folder of its own yet.
pub fn public_path(mechanic: &str, path: &str) -> String {
    let path = path.trim_matches('/');
    match letter_for(mechanic) {
        Some(letter) => format!("/{letter}/{path}"),
        None => format!("/play/{path}"),
    }
}

/// The map as the API / console shows it.
pub fn listing() -> serde_json::Value {
    serde_json::json!(SHORT_PATHS
        .iter()
        .map(|s| serde_json::json!({
            "letter": s.letter,
            "mechanic": s.mechanic,
            "label": s.label,
            "path_template": format!("/{}/{{path}}", s.letter),
        }))
        .collect::<Vec<_>>())
}

/// The campaign `ident` (its path or legacy slug) inside ONE workspace, as
/// `(public path, mechanic)`. Only a campaign that has a public page (active or paused) resolves.
pub async fn resolve_in_workspace(
    pool: &PgPool,
    workspace_id: Uuid,
    ident: &str,
) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT path, type FROM campaigns
          WHERE (lower(path) = lower($1) OR slug = $1) AND status IN ('active', 'paused')
            AND workspace_id = $2
          LIMIT 1",
    )
    .bind(ident)
    .bind(workspace_id)
    .fetch_optional(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_in_the_map_has_exactly_one_mechanic() {
        for s in SHORT_PATHS {
            assert_eq!(mechanic_for(s.letter), Some(s.mechanic), "{}", s.letter);
        }
        assert_eq!(SHORT_PATHS.len(), 11);
        let mut letters: Vec<&str> = SHORT_PATHS.iter().map(|s| s.letter).collect();
        letters.sort_unstable();
        letters.dedup();
        assert_eq!(letters.len(), 11, "a letter is used twice");
    }

    #[test]
    fn the_owner_map_is_the_one_that_ships() {
        let want = [
            ("quiz", "/q/x"),
            ("spin_wheel", "/w/x"),
            ("scratch_card", "/c/x"),
            ("raffle", "/r/x"),
            ("gallery", "/g/x"),
            ("poll", "/p/x"),
            ("mystery", "/m/x"),
            ("long_form_qualifier", "/f/x"),
            ("chat", "/h/x"),
            ("countdown", "/n/x"),
            ("score_reveal", "/e/x"),
        ];
        for (mechanic, path) in want {
            assert_eq!(public_path(mechanic, "x"), path, "{mechanic}");
        }
        assert_eq!(public_path("personality", "x"), "/play/x");
    }

    #[test]
    fn a_folder_refuses_another_mechanics_campaign() {
        assert!(serves("w", "spin_wheel"));
        assert!(!serves("w", "quiz"));
        assert!(serves("q", "quiz"));
        assert!(
            serves("g", "spin_wheel"),
            "a gallery is a feature of any campaign"
        );
        assert!(serves("h", "chat_funnel"));
    }
}
