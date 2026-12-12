use super::{items, text_part, Activity, Duration, Serialize, Session, Value};
use serde::Deserialize;
use std::{borrow::Cow, collections::BTreeMap};

/// Generic arguments and opaque result fragments. Borrow native strings, own
/// only strings decoded from embedded JSON.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Data<'a> {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    Text(Cow<'a, str>),
    List(Vec<Data<'a>>),
    Object(BTreeMap<Cow<'a, str>, Data<'a>>),
}

impl<'a> From<&'a Value> for Data<'a> {
    fn from(v: &'a Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => Self::Number(n.clone()),
            Value::String(s) => Self::Text(Cow::Borrowed(s)),
            Value::Array(v) => Self::List(v.iter().map(Self::from).collect()),
            Value::Object(m) => Self::Object(
                m.iter()
                    .map(|(k, v)| (Cow::Borrowed(k.as_str()), v.into()))
                    .collect(),
            ),
        }
    }
}

impl Data<'_> {
    pub fn text(&self) -> Option<&str> {
        if let Self::Text(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn field(&self, name: &str) -> Option<&Self> {
        if let Self::Object(fields) = self {
            fields.get(name)
        } else {
            None
        }
    }
    fn decode(self) -> Self {
        self.text()
            .filter(|s| s.trim_start().starts_with(['{', '[']))
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(self)
    }
}

#[derive(Debug, Serialize)]
pub struct Tool<'a> {
    pub name: Option<&'a str>,
    pub calls: Vec<Call<'a>>,
    pub results: Vec<ToolResult<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Call<'a> {
    pub line: usize,
    pub arguments: Option<Data<'a>>,
    #[serde(skip)]
    input_script: Option<&'a str>,
}

impl Call<'_> {
    fn field(&self, key: &str) -> Option<&str> {
        self.arguments.as_ref()?.field(key)?.text()
    }
    pub fn path(&self) -> Option<&str> {
        self.field("path").or_else(|| self.field("file_path"))
    }
    pub fn cwd(&self) -> Option<&str> {
        self.field("cwd").or_else(|| self.field("workdir"))
    }
    pub fn command(&self) -> Option<Command<'_>> {
        let args = self.arguments.as_ref()?;
        match args.field("cmd").or_else(|| args.field("command"))? {
            Data::List(values) => values
                .iter()
                .map(Data::text)
                .collect::<Option<Vec<_>>>()
                .map(Command::Argv),
            value => value.text().map(Command::Line),
        }
    }
    pub fn script(&self) -> Option<&str> {
        self.input_script
            .or_else(|| self.field("script"))
            .or_else(|| self.field("code"))
    }
}

#[derive(Debug, Serialize)]
pub struct ToolResult<'a> {
    pub line: usize,
    pub parts: Option<Vec<Part<'a>>>,
}

#[derive(Debug, Serialize)]
pub enum Part<'a> {
    Text(Cow<'a, str>),
    Command(CommandOutput<'a>),
    Other(Data<'a>),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CommandOutput<'a> {
    #[serde(borrow)]
    pub output: Cow<'a, str>,
    pub exit_code: Option<i64>,
    pub session_id: Option<u64>,
    #[serde(borrow)]
    pub chunk_id: Option<Cow<'a, str>>,
    pub wall_time_seconds: Option<f64>,
    pub original_token_count: Option<u64>,
}

impl CommandOutput<'_> {
    pub fn duration(&self) -> Option<Duration> {
        Duration::try_from_secs_f64(self.wall_time_seconds?).ok()
    }
}

// A result may mix plain text with individual JSON-encoded execution chunks.
// Interpret the envelope only, never parse its output as another command.
fn part(v: &Value) -> Part<'_> {
    // Don't discard fields from an arbitrary result object that also has a text key.
    let text =
        if v.is_string() || v["type"].is_string() || v.as_object().is_some_and(|m| m.len() == 1) {
            text_part(v)
        } else {
            None
        };
    let chunk = match text {
        Some(t) if t.trim_start().starts_with('{') => serde_json::from_str::<CommandOutput>(t).ok(),
        None if v.is_object() => CommandOutput::deserialize(v).ok(),
        _ => None,
    };
    if let Some(c) = chunk {
        if c.exit_code.is_some() || c.session_id.is_some() || c.chunk_id.is_some() {
            return Part::Command(c);
        }
    }
    match text
        .map_or_else(|| Data::from(v), |s| Data::Text(Cow::Borrowed(s)))
        .decode()
    {
        Data::Text(t) => Part::Text(t),
        other => Part::Other(other),
    }
}

fn parts(v: &Value) -> Option<Vec<Part<'_>>> {
    (!v.is_null()).then(|| items(v).map(part).collect())
}

impl Session {
    pub(super) fn tool<'a>(&'a self, a: &'a Activity) -> Tool<'a> {
        let mut tool = Tool {
            name: None,
            calls: Vec::new(),
            results: Vec::new(),
        };
        for o in &a.details {
            let v = self.value(o).unwrap_or(&Value::Null);
            match o.role.as_str() {
                "function_call" | "custom_tool_call" => {
                    tool.name = v["name"].as_str().filter(|s| !s.is_empty()).or(tool.name);
                    let input_script = v["input"].as_str().filter(|_| v["name"] == "exec");
                    let arguments = match (&v["arguments"], &v["input"]) {
                        (Value::Null, Value::Null) => None,
                        (Value::Null, input) if input_script.is_some() => Some(Data::from(input)),
                        (Value::Null, input) => Some(Data::from(input).decode()),
                        (Value::String(s), _) => Some(
                            serde_json::from_str(s)
                                .unwrap_or_else(|_| Data::Text(Cow::Borrowed(s))),
                        ),
                        (args, _) => Some(Data::from(args)),
                    };
                    tool.calls.push(Call {
                        line: o.line,
                        arguments,
                        input_script,
                    });
                }
                "function_call_output" | "custom_tool_call_output" => {
                    tool.results.push(ToolResult {
                        line: o.line,
                        parts: parts(v),
                    });
                }
                _ => {}
            }
        }
        tool
    }
}

#[derive(Debug, Serialize)]
pub struct Shell<'a> {
    pub command: Option<Command<'a>>,
    pub shell: Option<&'a str>,
    pub script: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub paths: Vec<&'a str>,
    pub exit_code: Option<i64>,
    pub output: Option<Vec<Part<'a>>>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub enum Command<'a> {
    Line(&'a str),
    Argv(Vec<&'a str>),
}

fn wrapper<'a>(argv: &[&'a str]) -> Option<(&'a str, &'a str)> {
    let [exe, rest @ ..] = argv else { return None };
    let name = exe.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let flags: &[&str] = match name.trim_end_matches(".exe") {
        "pwsh" | "powershell" => &["-command", "-c"],
        "sh" | "bash" | "zsh" | "dash" | "fish" => &["-c", "-lc"],
        "cmd" => &["/c"],
        _ => return None,
    };
    let index = rest
        .iter()
        .position(|arg| flags.iter().any(|f| arg.eq_ignore_ascii_case(f)))?;
    Some((exe, *rest.get(index + 1)?))
}

pub(super) fn shell<'a>(a: &Activity, v: &'a Value) -> Shell<'a> {
    let command = match &v["command"] {
        Value::String(s) => Some(Command::Line(s)),
        Value::Array(args) => args
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
            .map(Command::Argv),
        _ => None,
    };
    let (shell, script) = match &command {
        Some(Command::Argv(args)) => wrapper(args).unzip(),
        _ => (None, None),
    };
    Shell {
        command,
        shell,
        script,
        cwd: v["cwd"].as_str(),
        paths: items(&v["parsed_cmd"])
            .filter_map(|c| c["path"].as_str())
            .collect(),
        exit_code: a
            .records
            .iter()
            .rev()
            .find_map(|r| r.native.get("exit_code")?.as_i64()),
        // Raw stdout stays verbatim even if the process printed JSON.
        output: match &v["output"] {
            Value::String(t) => Some(vec![Part::Text(Cow::Borrowed(t))]),
            value => parts(value),
        },
    }
}

#[derive(Debug, Serialize)]
pub struct Files<'a> {
    pub changes: Option<Vec<Change<'a>>>,
    pub stdout: Option<&'a str>,
    pub stderr: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct Change<'a> {
    pub path: &'a str,
    pub operation: Option<Operation<'a>>,
    pub destination: Option<&'a str>,
    pub diff: Option<&'a str>,
    pub content: Option<&'a str>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub enum Operation<'a> {
    Add,
    Update,
    Delete,
    Move,
    Other(&'a str),
}

pub(super) fn files(v: &Value) -> Files<'_> {
    let changes = v["changes"].as_object().map(|map| {
        map.iter()
            .map(|(path, c)| Change {
                path,
                operation: c["type"].as_str().map(|t| match t {
                    "add" | "create" => Operation::Add,
                    "update" | "modify" => Operation::Update,
                    "delete" | "remove" => Operation::Delete,
                    "move" | "rename" => Operation::Move,
                    _ => Operation::Other(t),
                }),
                destination: c["move_path"].as_str(),
                diff: c["unified_diff"].as_str().or_else(|| c["diff"].as_str()),
                content: c["content"].as_str(),
            })
            .collect()
    });
    Files {
        changes,
        stdout: v["stdout"].as_str(),
        stderr: v["stderr"].as_str(),
    }
}
