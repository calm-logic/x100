use serde_json::{Value, json};
use x100_core::id::AgentId;

use super::{array, effort_range, id, money, object, one_of, team_lead_spec, text, variant};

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
    let agent = |what| id(AgentId::PREFIX, what);
    let team_change = one_of(
        vec![
            variant("add_team_lead", team_lead_spec()),
            variant(
                "fold",
                object(
                    &[
                        ("team_lead", agent("The team lead.")),
                        ("into", agent("Its new lead.")),
                    ],
                    &[],
                ),
            ),
            variant(
                "promote",
                object(
                    &[
                        ("worker", agent("The worker.")),
                        ("effort", effort_range("Its range as a lead.")),
                        ("budget", money("Its budget.")),
                    ],
                    &[],
                ),
            ),
            variant("retire", object(&[("agent", agent("The agent."))], &[])),
            variant(
                "charter",
                object(
                    &[
                        ("agent", agent("A lead or a worker, not the project lead.")),
                        ("charter", text("What it is for, as it should read now.")),
                    ],
                    &[],
                ),
            ),
        ],
        "A change to the team.",
    );
    let signals = || {
        array(
            json!({ "type": "integer", "minimum": 1 }),
            "The event numbers of the signals that prompted this, as your reflection task lists \
             them. Empty only when it lists none.",
        )
    };
    json!({
        "type": "object",
        "description": "What to propose.",
        "properties": {
            "skill": object(
                &[("change", change), ("signals", signals())],
                &[],
            ),
            "team": object(
                &[
                    ("changes", array(team_change, "The changes.")),
                    ("telemetry", text("What prompted them.")),
                    ("team_toml", text("The team as it would be.")),
                    ("signals", signals()),
                ],
                &[],
            ),
        },
        "oneOf": [
            { "required": ["skill"] },
            { "required": ["team"] },
        ],
        "additionalProperties": false,
    })
}
