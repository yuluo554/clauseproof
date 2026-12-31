//! clauseproof CLI: argument parsing + dispatch; all presentation lives here
//! (mirrors legacy `clauseproof/cli.py` + `clauseproof/io/render.py`).

mod help_text;

use clauseproof_core::basis::Basis;
use clauseproof_core::packs::Registry;
use organ_core::cli::crlf_translate;
use organ_core::exit::{OrganError, EXIT_CONTRACT, EXIT_INPUT, EXIT_OK};
use organ_core::json::JsonValue;
use organ_core::ledger::{Record, Report};
use std::io::Write;

pub const PRODUCT: &str = "clauseproof";
pub const VERSION: &str = "0.1.0.dev0";

fn write_stdout(text: &str) {
    let bytes = crlf_translate(text.as_bytes());
    let _ = std::io::stdout().write_all(&bytes);
    let _ = std::io::stdout().flush();
}

fn write_stderr(text: &str) {
    let bytes = crlf_translate(text.as_bytes());
    let _ = std::io::stderr().write_all(&bytes);
    let _ = std::io::stderr().flush();
}

fn json_line(payload: &JsonValue) -> String {
    let mut s = payload.to_python();
    s.push('\n');
    s
}

fn lines_text(lines: &[String]) -> String {
    let mut s = String::new();
    for line in lines {
        s.push_str(line);
        s.push('\n');
    }
    s
}

fn emit(payload: Option<&JsonValue>, lines: &[String], as_json: bool) {
    if as_json {
        write_stdout(&json_line(payload.expect("payload")));
    } else {
        write_stdout(&lines_text(lines));
    }
}

// --------------------------------------------------------------------- argparse
struct ArgError {
    usage: &'static str,
    prog: &'static str,
    msg: String,
}

fn help_for_prog(prog: &str) -> &'static str {
    match prog {
        "clauseproof" => help_text::HELP_MAIN,
        "clauseproof list" => help_text::HELP_LIST,
        "clauseproof check" => help_text::HELP_CHECK,
        "clauseproof matter" => help_text::HELP_MATTER,
        "clauseproof matter init" => help_text::HELP_MATTER_INIT,
        "clauseproof matter decide" => help_text::HELP_MATTER_DECIDE,
        "clauseproof decision" => help_text::HELP_DECISION,
        "clauseproof decision assemble" => help_text::HELP_DECISION_ASSEMBLE,
        "clauseproof decision verify" => help_text::HELP_DECISION_VERIFY,
        _ => help_text::HELP_MAIN,
    }
}

impl ArgError {
    fn into_organ(self) -> OrganError {
        let usage = if self.usage.is_empty() {
            usage_line(help_for_prog(self.prog))
        } else {
            self.usage.to_string()
        };
        let text = format!("{}\n{}: error: {}\n", usage, self.prog, self.msg);
        OrganError::new(EXIT_INPUT, "ArgparseError", text)
    }
}

fn str_field<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

fn int_field(v: &JsonValue, key: &str) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(0)
}

// --------------------------------------------------------------------- render
fn cmd_list(registry: &Registry, as_json: bool) -> Result<i32, OrganError> {
    if as_json {
        emit(Some(&registry.list_json()), &[], true);
        return Ok(EXIT_OK);
    }
    emit(None, &registry.list_lines(), false);
    Ok(EXIT_OK)
}

fn cmd_check(
    registry: &Registry,
    slug: &str,
    input: &str,
    basis_path: Option<&str>,
    as_json: bool,
) -> Result<i32, OrganError> {
    // pack lookup happens before reading the subject (legacy order)
    let pack = registry.get(slug)?;
    let subject = organ_core::io::read_json(input)?;
    if subject.as_object().is_none() {
        return Err(OrganError::value_error("输入必须是 JSON 对象"));
    }
    let missing: Vec<&str> = pack
        .input_fields
        .iter()
        .filter(|name| subject.get(name.as_str()).is_none())
        .map(|s| s.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(OrganError::value_error(format!(
            "输入缺少必填字段：{}",
            missing.join(", ")
        )));
    }
    let basis = match basis_path {
        Some(p) => Basis::from_json(p)?,
        None => Basis::empty(),
    };
    let records = (pack.evaluate)(&subject, &basis)?;
    let report = Report::clauseproof(
        PRODUCT,
        &pack.slug,
        &pack.version,
        &organ_core::io::subject_label(input),
        records,
    )?;
    let code = report.exit_code();
    if as_json {
        write_stdout(&report.json_text());
    } else {
        let where_of = |r: &Record| -> String {
            match &r.basis_ref {
                Some(fields) => {
                    let path = fields
                        .get(1)
                        .map(|(_, v)| v.as_str().unwrap_or(""))
                        .unwrap_or("");
                    let version = fields
                        .get(2)
                        .map(|(_, v)| v.as_str().unwrap_or(""))
                        .unwrap_or("");
                    format!("{} ({})", path, version)
                }
                None => "无锚点".to_string(),
            }
        };
        let summary_tail = format!(
            "合计 {} 条，阻断 {} 条（pass={} fail={} na={}）",
            report.total(),
            report.blocking().len(),
            report.count("pass"),
            report.count("fail"),
            report.count("not_applicable")
        );
        let lines = report.lines(&where_of, &summary_tail);
        write_stdout(&lines_text(&lines));
    }
    Ok(code)
}

fn matter_init_output(matter: &JsonValue, as_json: bool) {
    let storage = matter.get("storage").cloned().unwrap_or(JsonValue::Null);
    let file_name = str_field(&storage, "file_name").to_string();
    let payload = JsonValue::obj(vec![
        ("schema_version", JsonValue::str("r2.0")),
        ("command", JsonValue::str("matter init")),
        ("matter_id", JsonValue::str(str_field(matter, "matter_id"))),
        ("status", JsonValue::str(str_field(matter, "status"))),
        (
            "content_sha256",
            JsonValue::str(str_field(matter, "content_sha256")),
        ),
        ("storage", storage.clone()),
        ("file", JsonValue::str(file_name.clone())),
        ("published", JsonValue::Bool(false)),
        ("exit_code", JsonValue::Int(0)),
    ]);
    let lines = vec![
        format!(
            "matter init :: {} :: .staging/{}",
            str_field(matter, "matter_id"),
            file_name
        ),
        format!("content_sha256={}", str_field(matter, "content_sha256")),
        "仅写 staging，未发布最终 matter".to_string(),
    ];
    emit(Some(&payload), &lines, as_json);
}

fn matter_decide_output(payload: &JsonValue, as_json: bool) {
    if as_json {
        emit(Some(payload), &[], true);
        return;
    }
    let mut lines = vec![format!(
        "matter decide :: {} :: {}",
        str_field(payload, "matter_id"),
        str_field(payload, "matter_sha256")
    )];
    if let Some(results) = payload.get("results").and_then(|r| r.as_array()) {
        for result in results {
            let summary = result.get("summary").cloned().unwrap_or(JsonValue::Null);
            lines.push(format!(
                "  {} {}/{} :: {} 条（pass={} fail={} na={} blocked={}）→ {}",
                str_field(result, "coordinate_role"),
                int_field(result, "year"),
                str_field(result, "region"),
                int_field(result, "record_count"),
                int_field(&summary, "pass_count"),
                int_field(&summary, "fail_count"),
                int_field(&summary, "not_applicable_count"),
                int_field(&summary, "blocked_count"),
                str_field(result, "verdict"),
            ));
        }
    }
    if str_field(payload, "status") == "blocked" {
        lines.push("阻断：open blocking pending；未出确定结论".to_string());
    }
    lines.push(format!(
        "判定：{}；退出码 {}",
        str_field(payload, "verdict"),
        int_field(payload, "exit_code")
    ));
    emit(None, &lines, false);
}

fn decision_assemble_output(decision: &JsonValue, exit_code: i32, as_json: bool) {
    let results = decision
        .get("results")
        .and_then(|r| r.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let verdicts: Vec<String> = results
        .iter()
        .map(|r| str_field(r, "verdict").to_string())
        .collect();
    let verdict = if str_field(decision, "status") == "blocked" {
        "blocked"
    } else if verdicts.iter().any(|v| v == "fail") {
        "fail"
    } else {
        "pass"
    };
    let storage = decision.get("storage").cloned().unwrap_or(JsonValue::Null);
    let file_name = str_field(&storage, "file_name").to_string();
    let record_counts: Vec<JsonValue> = results
        .iter()
        .map(|r| {
            JsonValue::Int(
                r.get("records")
                    .and_then(|x| x.as_array())
                    .map(|a| a.len() as i64)
                    .unwrap_or(0),
            )
        })
        .collect();
    let differences = decision
        .get("differences")
        .and_then(|d| d.as_array())
        .map(|a| a.len() as i64)
        .unwrap_or(0);
    let counts_text: Vec<String> = record_counts
        .iter()
        .map(|v| v.as_i64().unwrap_or(0).to_string())
        .collect();
    let payload = JsonValue::obj(vec![
        ("schema_version", JsonValue::str("r2.0")),
        ("command", JsonValue::str("decision assemble")),
        (
            "decision_id",
            JsonValue::str(str_field(decision, "decision_id")),
        ),
        (
            "matter_id",
            JsonValue::str(str_field(decision, "matter_id")),
        ),
        ("status", JsonValue::str(str_field(decision, "status"))),
        ("verdict", JsonValue::str(verdict)),
        (
            "content_sha256",
            JsonValue::str(str_field(decision, "content_sha256")),
        ),
        ("storage", storage),
        ("file", JsonValue::str(file_name.clone())),
        ("record_counts", JsonValue::Array(record_counts)),
        ("differences", JsonValue::Int(differences)),
        ("published", JsonValue::Bool(false)),
        ("exit_code", JsonValue::Int(exit_code as i64)),
    ]);
    let lines = vec![
        format!(
            "decision assemble :: {} :: .staging/{}",
            str_field(decision, "decision_id"),
            file_name
        ),
        format!(
            "status={} verdict={} records={} differences={}",
            str_field(decision, "status"),
            verdict,
            counts_text.join("/"),
            differences
        ),
        format!("content_sha256={}", str_field(decision, "content_sha256")),
        "仅写 staging，未发布最终 decision".to_string(),
    ];
    emit(Some(&payload), &lines, as_json);
}

fn decision_verify_output(result: &clauseproof_r2::VerifyOutcome, as_json: bool) {
    let verify = &result.verify;
    let integrity = verify.get("integrity").cloned().unwrap_or(JsonValue::Null);
    let recompute = verify.get("recompute").cloned().unwrap_or(JsonValue::Null);
    let stale = verify.get("stale").cloned().unwrap_or(JsonValue::Null);
    let storage = verify.get("storage").cloned().unwrap_or(JsonValue::Null);
    let amounts: Vec<JsonValue> = verify
        .get("coordinate_results")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .map(|item| {
                    item.get("recomputed_result_amount")
                        .cloned()
                        .unwrap_or(JsonValue::Null)
                })
                .collect()
        })
        .unwrap_or_default();
    let amount_text: Vec<String> = amounts
        .iter()
        .map(|v| match v {
            JsonValue::Str(s) => s.clone(),
            other => other.to_python(),
        })
        .collect();
    let payload = JsonValue::obj(vec![
        ("schema_version", JsonValue::str("r2.0")),
        ("command", JsonValue::str("decision verify")),
        ("verify_id", JsonValue::str(str_field(verify, "verify_id"))),
        ("matter_id", JsonValue::str(str_field(verify, "matter_id"))),
        (
            "decision_id",
            JsonValue::str(str_field(verify, "decision_id")),
        ),
        (
            "decision_sha256",
            JsonValue::str(str_field(verify, "decision_sha256")),
        ),
        (
            "integrity_decision_sha256_matched",
            integrity
                .get("decision_sha256_matched")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "recompute_status",
            recompute.get("status").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "records_compared",
            recompute
                .get("records_compared")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "records_matched",
            recompute
                .get("records_matched")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        ("coordinate_amounts", JsonValue::Array(amounts)),
        (
            "outcome",
            verify.get("outcome").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "stale",
            stale.get("is_stale").cloned().unwrap_or(JsonValue::Null),
        ),
        ("storage", storage.clone()),
        ("file", JsonValue::str(str_field(&storage, "file_name"))),
        ("published", JsonValue::Bool(result.published)),
        (
            "published_files",
            JsonValue::Array(
                result
                    .published_files
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        ("message", JsonValue::str(result.message.clone())),
        ("exit_code", JsonValue::Int(result.exit_code as i64)),
    ]);
    if as_json {
        emit(Some(&payload), &[], true);
        return;
    }
    let mut lines = vec![
        format!(
            "decision verify :: {} :: .staging/{}",
            str_field(verify, "verify_id"),
            str_field(&storage, "file_name")
        ),
        format!(
            "outcome={} recompute={} records={}/{} integrity={} stale={}",
            py_scalar(verify.get("outcome")),
            py_scalar(recompute.get("status")),
            py_scalar(recompute.get("records_matched")),
            py_scalar(recompute.get("records_compared")),
            py_scalar(integrity.get("decision_sha256_matched")),
            py_scalar(stale.get("is_stale")),
        ),
        format!("坐标金额：{}", amount_text.join(" / ")),
        format!("说明：{}", result.message),
    ];
    if result.published {
        lines.push(format!(
            "已发布最终三件套：{}",
            result.published_files.join(", ")
        ));
    } else {
        lines.push("未发布（只写 staging verify）".to_string());
    }
    emit(None, &lines, false);
}

fn py_scalar(v: Option<&JsonValue>) -> String {
    match v {
        None => "None".to_string(),
        Some(JsonValue::Str(s)) => s.clone(),
        Some(other) => organ_core::json::py_str(other),
    }
}

// --------------------------------------------------------------------- parsing helpers
type ParsedOpts = (Vec<(String, String)>, Vec<String>, Vec<String>);

fn parse_opts(
    args: &[String],
    value_opts: &[&str],
    flag_opts: &[&str],
    usage: &'static str,
    prog: &'static str,
) -> Result<ParsedOpts, ArgError> {
    let mut values: Vec<(String, String)> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let tok = &args[i];
        if tok == "-h" || tok == "--help" {
            return Err(ArgError {
                usage,
                prog,
                msg: "__HELP__".to_string(),
            });
        }
        if let Some(rest) = tok.strip_prefix("--") {
            let (name, inline) = match rest.split_once('=') {
                Some((n, v)) => (format!("--{}", n), Some(v.to_string())),
                None => (format!("--{}", rest), None),
            };
            if value_opts.contains(&name.as_str()) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        match args.get(i) {
                            Some(v) => v.clone(),
                            None => {
                                return Err(ArgError {
                                    usage,
                                    prog,
                                    msg: format!("argument {}: expected one argument", name),
                                })
                            }
                        }
                    }
                };
                values.push((name, value));
            } else if flag_opts.contains(&name.as_str()) {
                if inline.is_some() {
                    return Err(ArgError {
                        usage,
                        prog,
                        msg: format!("argument {}: ignored explicit argument", name),
                    });
                }
                flags.push(name);
            } else {
                return Err(ArgError {
                    usage,
                    prog,
                    msg: format!("unrecognized arguments: {}", tok),
                });
            }
        } else {
            positionals.push(tok.clone());
        }
        i += 1;
    }
    Ok((values, flags, positionals))
}

fn get_value<'a>(values: &'a [(String, String)], name: &str) -> Option<&'a str> {
    values
        .iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn require_values(
    values: &[(String, String)],
    required: &[&str],
    usage: &'static str,
    prog: &'static str,
) -> Result<(), ArgError> {
    let missing: Vec<String> = required
        .iter()
        .filter(|name| get_value(values, name).is_none())
        .map(|s| s.to_string())
        .collect();
    if !missing.is_empty() {
        return Err(ArgError {
            usage,
            prog,
            msg: format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        });
    }
    Ok(())
}

fn has_flag(flags: &[String], name: &str) -> bool {
    flags.iter().any(|f| f == name)
}

// --------------------------------------------------------------------- dispatch
fn dispatch(args: &[String]) -> Result<i32, OrganError> {
    let registry = clauseproof_organs::registry::load();
    if args.is_empty() {
        write_stdout(help_text::HELP_MAIN);
        return Ok(EXIT_OK);
    }
    let first = args[0].as_str();
    match first {
        "-h" | "--help" => {
            write_stdout(help_text::HELP_MAIN);
            Ok(EXIT_OK)
        }
        "--version" => {
            write_stdout(&format!("{} {}\n", PRODUCT, VERSION));
            Ok(EXIT_OK)
        }
        "list" => {
            let rest = &args[1..];
            let (values, flags, positionals) =
                parse_opts(rest, &[], &["--json"], "", "clauseproof list")
                    .map_err(map_help(help_text::HELP_LIST))?;
            let _ = values;
            if !positionals.is_empty() {
                return Err(ArgError {
                    usage: "",
                    prog: "clauseproof list",
                    msg: format!("unrecognized arguments: {}", positionals.join(" ")),
                }
                .into_organ());
            }
            cmd_list(&registry, has_flag(&flags, "--json"))
        }
        "check" => {
            let rest = &args[1..];
            let (values, flags, positionals) = parse_opts(
                rest,
                &["--input", "--basis"],
                &["--json"],
                "",
                "clauseproof check",
            )
            .map_err(map_help(help_text::HELP_CHECK))?;
            if positionals.len() != 1 {
                // argparse: missing slug (positional) or extras
                let missing: Vec<&str> = if positionals.is_empty() {
                    vec!["slug"]
                } else {
                    vec![]
                };
                let mut req: Vec<&str> = Vec::new();
                req.extend(missing);
                if get_value(&values, "--input").is_none() {
                    req.push("--input");
                }
                if !req.is_empty() {
                    return Err(ArgError {
                        usage: "",
                        prog: "clauseproof check",
                        msg: format!("the following arguments are required: {}", req.join(", ")),
                    }
                    .into_organ());
                }
                return Err(ArgError {
                    usage: "",
                    prog: "clauseproof check",
                    msg: format!("unrecognized arguments: {}", positionals[1..].join(" ")),
                }
                .into_organ());
            }
            let input = match get_value(&values, "--input") {
                Some(v) => v,
                None => {
                    return Err(ArgError {
                        usage: "",
                        prog: "clauseproof check",
                        msg: "the following arguments are required: --input".to_string(),
                    }
                    .into_organ())
                }
            };
            cmd_check(
                &registry,
                &positionals[0],
                input,
                get_value(&values, "--basis"),
                has_flag(&flags, "--json"),
            )
        }
        "matter" => {
            let rest = &args[1..];
            if rest.is_empty() {
                write_stderr("matter 需要子命令：init 或 decide\n");
                return Ok(EXIT_INPUT);
            }
            if rest[0] == "-h" || rest[0] == "--help" {
                write_stdout(help_text::HELP_MATTER);
                return Ok(EXIT_OK);
            }
            let sub = rest[0].as_str();
            let sub_rest = &rest[1..];
            match sub {
                "init" => {
                    let (values, flags, positionals) = parse_opts(
                        sub_rest,
                        &["--request", "--out"],
                        &["--json"],
                        "",
                        "clauseproof matter init",
                    )
                    .map_err(map_help(help_text::HELP_MATTER_INIT))?;
                    if !positionals.is_empty() {
                        return Err(ArgError {
                            usage: "",
                            prog: "clauseproof matter init",
                            msg: format!("unrecognized arguments: {}", positionals.join(" ")),
                        }
                        .into_organ());
                    }
                    require_values(&values, &["--request", "--out"], "", "clauseproof matter init")
                        .map_err(|e| e.into_organ())?;
                    let request = get_value(&values, "--request").unwrap();
                    let out = get_value(&values, "--out").unwrap();
                    let matter = clauseproof_r2::init_matter(request, out)?;
                    matter_init_output(&matter, has_flag(&flags, "--json"));
                    Ok(EXIT_OK)
                }
                "decide" => {
                    let (values, flags, positionals) = parse_opts(
                        sub_rest,
                        &["--matter", "--basis", "--out"],
                        &["--json"],
                        "",
                        "clauseproof matter decide",
                    )
                    .map_err(map_help(help_text::HELP_MATTER_DECIDE))?;
                    if !positionals.is_empty() {
                        return Err(ArgError {
                            usage: "",
                            prog: "clauseproof matter decide",
                            msg: format!("unrecognized arguments: {}", positionals.join(" ")),
                        }
                        .into_organ());
                    }
                    require_values(&values, &["--matter", "--out"], "", "clauseproof matter decide")
                        .map_err(|e| e.into_organ())?;
                    let matter_path = get_value(&values, "--matter").unwrap();
                    let out = get_value(&values, "--out").unwrap();
                    let _ = out;
                    let matter = clauseproof_r2::load_matter(matter_path)?;
                    let pid = clauseproof_r2::pack_id_of(&matter)?;
                    let basis = clauseproof_r2::load_basis(get_value(&values, "--basis"), Some(pid.as_str()))?;
                    let (payload, code) = clauseproof_r2::decide(&matter, &basis)?;
                    matter_decide_output(&payload, has_flag(&flags, "--json"));
                    Ok(code)
                }
                other => {
                    Err(ArgError {
                        usage: "",
                        prog: "clauseproof matter",
                        msg: format!(
                            "argument matter_command: invalid choice: '{}' (choose from 'init', 'decide')",
                            other
                        ),
                    }
                    .into_organ())
                }
            }
        }
        "decision" => {
            let rest = &args[1..];
            if rest.is_empty() {
                write_stderr("decision 需要子命令：assemble 或 verify\n");
                return Ok(EXIT_INPUT);
            }
            if rest[0] == "-h" || rest[0] == "--help" {
                write_stdout(help_text::HELP_DECISION);
                return Ok(EXIT_OK);
            }
            let sub = rest[0].as_str();
            let sub_rest = &rest[1..];
            match sub {
                "assemble" => {
                    let (values, flags, positionals) = parse_opts(
                        sub_rest,
                        &["--matter", "--basis", "--out"],
                        &["--json"],
                        "",
                        "clauseproof decision assemble",
                    )
                    .map_err(map_help(help_text::HELP_DECISION_ASSEMBLE))?;
                    if !positionals.is_empty() {
                        return Err(ArgError {
                            usage: "",
                            prog: "clauseproof decision assemble",
                            msg: format!("unrecognized arguments: {}", positionals.join(" ")),
                        }
                        .into_organ());
                    }
                    require_values(&values, &["--matter", "--out"], "", "clauseproof decision assemble")
                        .map_err(|e| e.into_organ())?;
                    let matter_path = get_value(&values, "--matter").unwrap();
                    let out = get_value(&values, "--out").unwrap();
                    let matter = clauseproof_r2::load_matter(matter_path)?;
                    let pid = clauseproof_r2::pack_id_of(&matter)?;
                    let basis = clauseproof_r2::load_basis(get_value(&values, "--basis"), Some(pid.as_str()))?;
                    let (decision, code) = clauseproof_r2::assemble(&matter, &basis)?;
                    clauseproof_r2::write_decision(&decision, out)?;
                    decision_assemble_output(&decision, code, has_flag(&flags, "--json"));
                    Ok(code)
                }
                "verify" => {
                    let (values, flags, positionals) = parse_opts(
                        sub_rest,
                        &["--matter", "--basis", "--out", "--decision"],
                        &["--json"],
                        "",
                        "clauseproof decision verify",
                    )
                    .map_err(map_help(help_text::HELP_DECISION_VERIFY))?;
                    if !positionals.is_empty() {
                        return Err(ArgError {
                            usage: "",
                            prog: "clauseproof decision verify",
                            msg: format!("unrecognized arguments: {}", positionals.join(" ")),
                        }
                        .into_organ());
                    }
                    require_values(&values, &["--matter", "--out"], "", "clauseproof decision verify")
                        .map_err(|e| e.into_organ())?;
                    let matter_path = get_value(&values, "--matter").unwrap();
                    let out = get_value(&values, "--out").unwrap();
                    let matter = clauseproof_r2::load_matter(matter_path)?;
                    let pid = clauseproof_r2::pack_id_of(&matter)?;
                    let basis = clauseproof_r2::load_basis(get_value(&values, "--basis"), Some(pid.as_str()))?;
                    let decision_path = match get_value(&values, "--decision") {
                        Some(p) => p.to_string(),
                        None => clauseproof_r2::default_decision_path(out, str_field(&matter, "matter_id")),
                    };
                    let (decision, decision_bytes) = clauseproof_r2::read_decision(&decision_path)?;
                    let result = clauseproof_r2::verify_and_publish(&matter, &basis, &decision, &decision_bytes, out)?;
                    decision_verify_output(&result, has_flag(&flags, "--json"));
                    Ok(result.exit_code)
                }
                other => {
                    Err(ArgError {
                        usage: "",
                        prog: "clauseproof decision",
                        msg: format!(
                            "argument decision_command: invalid choice: '{}' (choose from 'assemble', 'verify')",
                            other
                        ),
                    }
                    .into_organ())
                }
            }
        }
        other => {
            if other.starts_with('-') {
                return Err(ArgError {
                    usage: "",
                    prog: "clauseproof",
                    msg: format!("unrecognized arguments: {}", other),
                }
                .into_organ());
            }
            Err(ArgError {
                usage: "",
                prog: "clauseproof",
                msg: format!(
                    "argument command: invalid choice: '{}' (choose from 'list', 'check', 'matter', 'decision')",
                    other
                ),
            }
            .into_organ())
        }
    }
}

fn map_help(help: &'static str) -> impl Fn(ArgError) -> OrganError {
    move |e: ArgError| {
        if e.msg == "__HELP__" {
            write_stdout(help);
            OrganError::new(0, "HelpDone", "")
        } else {
            let full_usage = usage_line(help);
            let text = format!("{}\n{}: error: {}\n", full_usage, e.prog, e.msg);
            OrganError::new(EXIT_INPUT, "ArgparseError", text)
        }
    }
}

fn usage_line(help: &str) -> String {
    help.lines().next().unwrap_or("").to_string()
}

fn run_inner(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(code) => code,
        Err(err) => {
            if err.name == "HelpDone" {
                return EXIT_OK;
            }
            if err.name == "ArgparseError" {
                write_stderr(&err.message);
                return EXIT_INPUT;
            }
            match err.name.as_str() {
                "R2ContractError" => {
                    write_stderr(&format!("契约违约：{}\n", err.message));
                    EXIT_CONTRACT
                }
                "R2InputError" => {
                    write_stderr(&format!("输入不合法：{}\n", err.message));
                    EXIT_INPUT
                }
                _ => {
                    if err.code == EXIT_INPUT {
                        write_stderr(&format!("输入不合法：{}\n", err.message));
                    } else {
                        write_stderr(&format!("{}: {}\n", err.name, err.message));
                    }
                    err.code
                }
            }
        }
    }
}

/// Run the CLI with the process arguments; returns the process exit code.
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with_args(&args)
}

/// Run the CLI with an explicit argument vector (used by tests and the in-process bench).
pub fn run_with_args(args: &[String]) -> i32 {
    run_inner(args)
}
