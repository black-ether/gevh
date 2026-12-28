use super::{items, text_part, Activity, Duration, Evidence, Serialize, Session, Status, Value};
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
    /// Native observation span, independent of execution or wrapper duration.
    pub call_to_result: Option<Duration>,
    pub name: Option<&'a str>,
    pub calls: Vec<Call<'a>>,
    pub results: Vec<ToolResult<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Call<'a> {
    pub line: usize,
    pub status: Option<&'a str>,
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
    pub wrapper: Option<ScriptWrapper<'a>>,
    pub parts: Option<Vec<Part<'a>>>,
}

#[derive(Debug, Serialize)]
pub struct ScriptWrapper<'a> {
    pub text: &'a str,
    pub status: Status,
    pub duration: Duration,
    pub evidence: Evidence,
}

fn script_wrapper(text: &str) -> Option<ScriptWrapper<'_>> {
    let mut lines = text.lines();
    let status = match lines.next()? {
        "Script completed" => Status::Completed,
        "Script failed" => Status::Failed,
        _ => return None,
    };
    let time = lines.next()?;
    let seconds = time
        .strip_prefix("Wall time ")
        .or_else(|| time.strip_prefix("Wall time: "))?
        .strip_suffix(" seconds")?
        .parse()
        .ok()?;
    if lines.next()? != "Output:" || lines.next().is_some() {
        return None;
    }
    Some(ScriptWrapper {
        text,
        status,
        duration: Duration::try_from_secs_f64(seconds).ok()?,
        evidence: Evidence::Inferred,
    })
}

#[derive(Debug, Serialize)]
pub enum Part<'a> {
    Text(Cow<'a, str>),
    Command(CommandOutput<'a>),
    Other(Data<'a>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandOutput<'a> {
    #[serde(skip_deserializing, default = "inferred")]
    pub evidence: Evidence,
    #[serde(borrow)]
    pub output: Cow<'a, str>,
    pub exit_code: Option<i64>,
    pub session_id: Option<u64>,
    #[serde(borrow)]
    pub chunk_id: Option<Cow<'a, str>>,
    pub wall_time_seconds: Option<f64>,
    pub original_token_count: Option<u64>,
}

fn inferred() -> Evidence {
    Evidence::Inferred
}

impl CommandOutput<'_> {
    pub fn duration(&self) -> Option<Duration> {
        Duration::try_from_secs_f64(self.wall_time_seconds?).ok()
    }
}

fn input_text(v: &Value) -> Option<&str> {
    if v["type"] == "input_text" && v.as_object()?.len() == 2 {
        v["text"].as_str()
    } else {
        None
    }
}

// Legacy exec emits JSON inside input_text. Require the complete envelope and
// exactly one of a process exit and a live session. Never recurse into stdout.
fn chunk(v: &Value) -> Option<CommandOutput<'_>> {
    let c: CommandOutput = serde_json::from_str(input_text(v)?).ok()?;
    c.duration()?;
    c.original_token_count?;
    (!c.chunk_id.as_deref()?.is_empty() && (c.exit_code.is_some() != c.session_id.is_some()))
        .then_some(c)
}

fn part(v: &Value, exec: bool) -> Part<'_> {
    if exec {
        if let Some(c) = chunk(v) {
            return Part::Command(c);
        }
    }
    // Don't discard fields from an arbitrary result object that also has a text key.
    let text = if v.is_string()
        || v.as_object()
            .is_some_and(|m| m.len() == 1 || (m.len() == 2 && m.contains_key("type")))
    {
        text_part(v)
    } else {
        None
    };
    match text
        .map_or_else(|| Data::from(v), |s| Data::Text(Cow::Borrowed(s)))
        .decode()
    {
        Data::Text(t) => Part::Text(t),
        other => Part::Other(other),
    }
}

fn result(line: usize, v: &Value, exec: bool) -> ToolResult<'_> {
    let exec = exec && v.is_array();
    let wrapper = if exec {
        input_text(&v[0]).and_then(script_wrapper)
    } else {
        None
    };
    let parts = (!v.is_null()).then(|| {
        items(v)
            .skip(usize::from(wrapper.is_some()))
            .map(|p| part(p, exec))
            .collect()
    });
    ToolResult {
        line,
        wrapper,
        parts,
    }
}

impl Session {
    fn legacy_exec(&self, a: &Activity) -> bool {
        // The reducer groups by native call ID, including result-first captures.
        // A missing or conflicting call cannot establish legacy part provenance.
        let mut calls = a.details.iter().filter(|o| o.role.ends_with("_call"));
        calls.next().is_some_and(|o| {
            o.role == "custom_tool_call"
                && self.value(o).is_some_and(|v| {
                    v["name"] == "exec" && crate::session::id(&v["call_id"]).is_some()
                })
        }) && calls.next().is_none()
    }

    pub(super) fn tool<'a>(&'a self, a: &'a Activity) -> Tool<'a> {
        let mut tool = self.tool_items(&a.details, self.legacy_exec(a));
        tool.call_to_result = super::response::tool_interval(self, a);
        tool
    }

    pub(super) fn input_tool<'a>(&'a self, item: &'a super::Occurrence) -> Tool<'a> {
        let exec = item.role == "custom_tool_call_output"
            && self.execution().any(|a| {
                a.kind == super::Kind::Tool
                    && a.details
                        .iter()
                        .any(|o| o.line == item.line && o.role == item.role)
                    && self.legacy_exec(a)
            });
        self.tool_items(std::slice::from_ref(item), exec)
    }

    fn tool_items<'a>(&'a self, items: &'a [super::Occurrence], exec: bool) -> Tool<'a> {
        let mut tool = Tool {
            call_to_result: None,
            name: None,
            calls: Vec::new(),
            results: Vec::new(),
        };
        for o in items {
            let v = self.value(o).unwrap_or(&Value::Null);
            match o.role.as_str() {
                "function_call" | "custom_tool_call" | "tool_call" => {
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
                        status: o.status.as_deref(),
                        arguments,
                        input_script,
                    });
                }
                "function_call_output" | "custom_tool_call_output" | "tool_output" => {
                    tool.results.push(result(
                        o.line,
                        v,
                        exec && o.role == "custom_tool_call_output",
                    ));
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

/// Recorded shell script from a CommandExecution-style command value.
pub(crate) fn command_script(v: &Value) -> Option<&str> {
    match &v["command"] {
        Value::String(s) => (!s.is_empty()).then_some(s.as_str()),
        Value::Array(args) => {
            let argv: Vec<&str> = args.iter().map(Value::as_str).collect::<Option<_>>()?;
            wrapper(&argv)
                .map(|(_, script)| script)
                .filter(|script| !script.is_empty())
        }
        _ => None,
    }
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
    let (mut shell, script) = match &command {
        Some(Command::Argv(args)) => wrapper(args).unzip(),
        _ => (None, None),
    };
    if shell.is_none() {
        shell = v["dialect"].as_str().or_else(|| v["shell"].as_str());
    }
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
            Value::Null => None,
            value => Some(
                items(value)
                    .map(|p| match text_part(p) {
                        Some(t) => Part::Text(Cow::Borrowed(t)),
                        None => Part::Other(Data::from(p)),
                    })
                    .collect(),
            ),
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
    pub added_lines: Option<u64>,
    pub removed_lines: Option<u64>,
    pub binary: Option<bool>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub enum Operation<'a> {
    Add,
    Update,
    Delete,
    Move,
    Other(&'a str),
}

fn file_operation(kind: &str) -> Operation<'_> {
    match kind {
        "add" | "create" | "created" => Operation::Add,
        "update" | "modify" | "modified" => Operation::Update,
        "delete" | "remove" | "deleted" => Operation::Delete,
        "move" | "rename" => Operation::Move,
        other => Operation::Other(other),
    }
}

pub(super) fn files(v: &Value) -> Files<'_> {
    let changes = if let Some(map) = v["changes"].as_object() {
        Some(
            map.iter()
                .map(|(path, c)| Change {
                    path,
                    operation: c["type"].as_str().map(file_operation),
                    destination: c["move_path"].as_str(),
                    diff: c["unified_diff"].as_str().or_else(|| c["diff"].as_str()),
                    content: c["content"].as_str(),
                    added_lines: None,
                    removed_lines: None,
                    binary: None,
                })
                .collect(),
        )
    } else {
        v["files"].as_array().map(|items| {
            items
                .iter()
                .filter_map(|c| {
                    let path = c["path"].as_str()?;
                    Some(Change {
                        path,
                        operation: c["classification"].as_str().map(file_operation),
                        destination: None,
                        diff: None,
                        content: None,
                        added_lines: c["added_lines"].as_u64(),
                        removed_lines: c["removed_lines"].as_u64(),
                        binary: c["binary"].as_bool(),
                    })
                })
                .collect()
        })
    };
    Files {
        changes,
        stdout: v["stdout"].as_str(),
        stderr: v["stderr"].as_str(),
    }
}
