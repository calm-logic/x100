//! Setting the objective from Settings: one prompt per field, the network last, each holding what
//! is in force so Enter keeps it, and then the daemon is asked to set it. Clearing asks first.

use x100_client::objective::Form;
use x100_core::id::ProjectId;
use x100_core::objective::Direction;

use crate::app::{App, Then};

/// The field a prompt asks for, with what was answered so far.
#[derive(Debug, Clone)]
pub struct Asked {
    step: Step,
    form: Form,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Command,
    Dir,
    Direction,
    EvalLimit,
    RoundBudget,
    RoundTime,
    Network,
}

impl Step {
    fn title(self) -> &'static str {
        match self {
            Step::Command => "The command that prints the score (run by /bin/sh -c)",
            Step::Dir => "Where it runs, relative to the project's root (empty for the root)",
            Step::Direction => "Which way is better: higher or lower",
            Step::EvalLimit => "The longest one run may take, such as 10m or 90s",
            Step::RoundBudget => "What one round may spend, in dollars",
            Step::RoundTime => "How long a round may run, such as 2h (empty for no limit)",
            Step::Network => {
                "Let the eval share this machine's network, which it needs to install \
                 dependencies? It can then reach the internet and anything listening on this \
                 machine: yes or no"
            }
        }
    }

    fn next(self) -> Option<Step> {
        Some(match self {
            Step::Command => Step::Dir,
            Step::Dir => Step::Direction,
            Step::Direction => Step::EvalLimit,
            Step::EvalLimit => Step::RoundBudget,
            Step::RoundBudget => Step::RoundTime,
            Step::RoundTime => Step::Network,
            Step::Network => return None,
        })
    }

    /// The text field the step fills; the direction and the network are choices, not text.
    fn field(self, form: &mut Form) -> Option<&mut String> {
        match self {
            Step::Command => Some(&mut form.command),
            Step::Dir => Some(&mut form.dir),
            Step::EvalLimit => Some(&mut form.eval_limit),
            Step::RoundBudget => Some(&mut form.round_budget),
            Step::RoundTime => Some(&mut form.round_time),
            Step::Direction | Step::Network => None,
        }
    }

    /// The word for what a choice holds now.
    fn chosen(self, form: &Form) -> &'static str {
        match (self, form.direction, form.network) {
            (Step::Direction, Direction::Higher, _) => "higher",
            (Step::Direction, Direction::Lower, _) => "lower",
            (_, _, true) => "yes",
            (_, _, false) => "no",
        }
    }

    /// Sets a choice from the word answered, or says which words it takes.
    fn choose(self, form: &mut Form, word: &str) -> Result<(), &'static str> {
        match (self, word.trim().to_ascii_lowercase().as_str()) {
            (Step::Direction, "higher" | "h") => form.direction = Direction::Higher,
            (Step::Direction, "lower" | "l") => form.direction = Direction::Lower,
            (Step::Direction, _) => return Err("Answer higher or lower"),
            (_, "yes" | "y") => form.network = true,
            (_, "no" | "n") => form.network = false,
            _ => return Err("Answer yes or no"),
        }
        Ok(())
    }
}

impl App {
    /// Enter on the objective: its fields in turn, starting from the one in force.
    pub(crate) fn ask_objective(&mut self, project: ProjectId) {
        let form = self
            .client
            .project(project)
            .and_then(|p| p.objective().map(|o| Form::of(&o.objective)))
            .unwrap_or_default();
        self.ask_step(Asked {
            step: Step::Command,
            form,
        });
    }

    fn ask_step(&mut self, mut asked: Asked) {
        let text = match asked.step.field(&mut asked.form) {
            Some(field) => field.clone(),
            None => asked.step.chosen(&asked.form).to_owned(),
        };
        let title = asked.step.title();
        self.ask_with(title, Then::Objective(asked), &text);
    }

    pub(crate) fn objective_answered(
        &mut self,
        project: ProjectId,
        mut asked: Asked,
        text: String,
    ) {
        match asked.step.field(&mut asked.form) {
            Some(field) => *field = text,
            None => {
                if let Err(why) = asked.step.choose(&mut asked.form, &text) {
                    return self.fail(why);
                }
            }
        }
        if let Some(next) = asked.step.next() {
            asked.step = next;
            return self.ask_step(asked);
        }
        match asked.form.read() {
            Err(why) => self.fail(why),
            Ok(objective) => {
                let client = self.client.clone();
                self.spawn(async move {
                    client.set_objective(project, Some(objective)).await?;
                    Ok("Set the objective".into())
                });
            }
        }
    }

    pub(crate) fn clear_objective(&mut self, project: ProjectId) {
        let client = self.client.clone();
        self.spawn(async move {
            client.set_objective(project, None).await?;
            Ok("Cleared the objective".into())
        });
    }
}
