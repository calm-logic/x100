use serde_json::{Value, json};

use super::{array, object, one_of, text, variant};

pub(super) fn proposal() -> Value {
    let skill_change = || {
        object(
            &[
                ("name", text("The skill's name.")),
                ("body", text("The skill, in Markdown.")),
            ],
            &[],
        )
    };
    let change = one_of(
        vec![
            variant("edit_skill", skill_change()),
            variant("new_skill", skill_change()),
        ],
        "The project skill change to commit.",
    );
    let signals = array(
        json!({ "type": "integer", "minimum": 1 }),
        "The event numbers of the signals that prompted this, as your reflection task lists \
         them. Empty only when it lists none.",
    );
    json!({
        "type": "object",
        "description": "What to propose.",
        "properties": {
            "skill": object(&[("change", change), ("signals", signals)], &[]),
        },
        "required": ["skill"],
        "additionalProperties": false,
    })
}
