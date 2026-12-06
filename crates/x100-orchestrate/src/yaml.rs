use serde_json::{Map, Number, Value};
use yaml_rust2::parser::{Event, EventReceiver, Parser};
use yaml_rust2::scanner::TScalarStyle;

enum Frame {
    Seq(Vec<Value>),
    Map(Map<String, Value>, Option<String>),
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    done: Option<Value>,
    documents: usize,
    error: Option<String>,
}

pub fn parse(text: &str) -> Result<Value, String> {
    let mut builder = Builder::default();
    Parser::new_from_str(text)
        .load(&mut builder, true)
        .map_err(|e| e.to_string())?;
    if let Some(error) = builder.error {
        return Err(error);
    }
    builder.done.ok_or_else(|| "the plan is empty".to_owned())
}

fn plain_value(text: &str) -> Value {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(n) = text.parse::<i64>() {
        return Value::Number(n.into());
    }
    let decimal = text.split_once('.').is_some_and(|(whole, frac)| {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        digits(whole.strip_prefix('-').unwrap_or(whole)) && digits(frac)
    });
    if decimal && let Some(n) = text.parse::<f64>().ok().and_then(Number::from_f64) {
        return Value::Number(n);
    }
    Value::String(text.to_owned())
}

impl Builder {
    fn fail(&mut self, why: &str) {
        self.error.get_or_insert_with(|| why.to_owned());
    }

    fn expects_key(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Map(_, None)))
    }

    fn place(&mut self, value: Value) {
        match self.stack.last_mut() {
            None => self.done = Some(value),
            Some(Frame::Seq(items)) => items.push(value),
            Some(Frame::Map(map, key)) => {
                let Some(key) = key.take() else {
                    return self.fail("a mapping key must be plain text");
                };
                if map.insert(key.clone(), value).is_some() {
                    self.fail(&format!("the key `{key}` appears twice in one mapping"));
                }
            }
        }
    }

    fn scalar(&mut self, text: String, style: TScalarStyle) {
        if let Some(Frame::Map(_, key @ None)) = self.stack.last_mut() {
            if style == TScalarStyle::Plain && text == "<<" {
                return self.fail("merge keys are not allowed");
            }
            *key = Some(text);
            return;
        }
        let value = match style {
            TScalarStyle::Plain => plain_value(&text),
            _ => Value::String(text),
        };
        self.place(value);
    }

    fn open(&mut self, frame: Frame, anchor: usize, tagged: bool) {
        if anchor != 0 || tagged {
            return self.fail("anchors and tags are not allowed");
        }
        if self.expects_key() {
            return self.fail("a mapping key must be plain text");
        }
        self.stack.push(frame);
    }

    fn close(&mut self) {
        let value = match self.stack.pop() {
            Some(Frame::Seq(items)) => Value::Array(items),
            Some(Frame::Map(map, _)) => Value::Object(map),
            None => return self.fail("unbalanced collection"),
        };
        self.place(value);
    }
}

impl EventReceiver for Builder {
    fn on_event(&mut self, ev: Event) {
        if self.error.is_some() {
            return;
        }
        match ev {
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
            Event::DocumentStart => {
                self.documents += 1;
                if self.documents > 1 {
                    self.fail("the plan must be one document");
                }
            }
            Event::Alias(_) => self.fail("aliases are not allowed"),
            Event::Scalar(text, style, anchor, tag) => {
                if anchor != 0 || tag.is_some() {
                    return self.fail("anchors and tags are not allowed");
                }
                self.scalar(text, style);
            }
            Event::SequenceStart(anchor, tag) => {
                self.open(Frame::Seq(Vec::new()), anchor, tag.is_some())
            }
            Event::MappingStart(anchor, tag) => {
                self.open(Frame::Map(Map::new(), None), anchor, tag.is_some())
            }
            Event::SequenceEnd | Event::MappingEnd => self.close(),
        }
    }
}
