use super::heredoc::parse_heredoc_literal;
use super::literal::{
    RequiredKind, extract_string_inner, parse_file_contents_reference, parse_value_literal,
};
use super::step::valid_binding_identifier;
use super::text_expression::{
    parse_heredoc_text_value_expression, parse_inline_text_value_expression,
};
use super::{ParseError, Rule};
use crate::model::{
    AssertionBlock, BytesOperation, DirExpectation, DirMatcher, ExitExpectation, Expectation,
    FileExpectation, FileMatcher, IgnoreEntry, LocatedSpan, LogicalExpectation, LogicalOperator,
    OutputExpectation, OutputMatcher, ProcessEvidence, RepresentationExpectation,
    RepresentedExpectation, Step, Subject, TextOperation,
};

/// Names of the expected-value positions that take a wrong-kind literal
/// diagnostic, one set per subject.
///
/// The operations themselves are parsed once for every subject; only the name
/// a diagnostic reports depends on which subject the script wrote.
struct ExpectedPositions {
    text_equals: &'static str,
    text_contains: &'static str,
    bytes_equals: &'static str,
}

const STDOUT_POSITIONS: ExpectedPositions = ExpectedPositions {
    text_equals: "`stdout text equals` expected text",
    text_contains: "`stdout text contains` expected text",
    bytes_equals: "`stdout bytes equals` expected value",
};
const STDERR_POSITIONS: ExpectedPositions = ExpectedPositions {
    text_equals: "`stderr text equals` expected text",
    text_contains: "`stderr text contains` expected text",
    bytes_equals: "`stderr bytes equals` expected value",
};
const FILE_POSITIONS: ExpectedPositions = ExpectedPositions {
    text_equals: "`file text equals` expected text",
    text_contains: "`file text contains` expected text",
    bytes_equals: "`file bytes equals` expected value",
};

pub(super) fn parse_assertion_block(pair: pest::iterators::Pair<Rule>) -> Result<Step, ParseError> {
    // assertion_block = { "assert" ~ ws* ~ "{" ~ (single_assert | multi_assert) ~ ws* ~ "}" }
    let body = pair
        .into_inner()
        .next()
        .expect("assertion_block must have body");

    let mut expectations = Vec::new();
    let mut ignores = Vec::new();
    // single_assert_entry holds one entry; multi_assert_entries promotes each line's entry.
    for entry in body.into_inner() {
        match entry.as_rule() {
            Rule::expectation => expectations.push(parse_expectation(entry)?),
            Rule::heredoc_expectation => expectations.push(parse_heredoc_expectation(entry)?),
            Rule::ignore_entry | Rule::heredoc_ignore_entry => {
                ignores.push(parse_ignore_entry(entry)?);
            }
            rule => unreachable!("unexpected rule in assertion block body: {rule:?}"),
        }
    }

    let block = AssertionBlock::with_ignores(expectations, ignores)
        .expect("grammar guarantees at least one entry in assertion block");
    Ok(Step::AssertionBlock(block))
}

fn parse_ignore_entry(pair: pest::iterators::Pair<Rule>) -> Result<IgnoreEntry, ParseError> {
    // ignore_entry = { ignore_target ~ quoted_string }
    // heredoc_ignore_entry = { ignore_target ~ heredoc_literal }
    let (line, column) = pair.line_col();
    let range = pair.as_span();
    let span = LocatedSpan {
        start: range.start(),
        end: range.end(),
        line,
        column,
    };
    let mut inner = pair.into_inner();
    let evidence = match inner.next().expect("ignore_entry names evidence").as_str() {
        "stdout" => ProcessEvidence::Stdout,
        "stderr" => ProcessEvidence::Stderr,
        "exit" => ProcessEvidence::Exit,
        other => unreachable!("grammar admits no other ignored evidence: {other}"),
    };
    let reason = inner.next().expect("ignore_entry has a reason");
    let reason = match reason.as_rule() {
        Rule::heredoc_literal => parse_heredoc_literal(reason)?.into_text(),
        _ => extract_string_inner(reason),
    };
    Ok(IgnoreEntry {
        evidence,
        reason,
        span,
    })
}

/// Parses the body of a `not` / `all` / `any` composition block: a single expectation on one line, one or more expectations each on their own line, or zero expectations.
fn parse_expectation_body(
    body: pest::iterators::Pair<Rule>,
) -> Result<Vec<Expectation>, ParseError> {
    match body.as_rule() {
        Rule::single_assert => {
            // single_assert = { ws* ~ expectation ~ ws* }
            let exp_pair = body
                .into_inner()
                .next()
                .expect("single_assert must have expectation");
            Ok(vec![parse_expectation(exp_pair)?])
        }
        Rule::multi_assert => {
            // multi_assert = { trail ~ assertion_or_heredoc_line+ ~ ws* }
            // assertion_line / heredoc_assertion_line are silent, so their
            // children (expectation / heredoc_expectation respectively) are
            // promoted directly here as a mix of the two rule kinds.
            body.into_inner()
                .map(|pair| match pair.as_rule() {
                    Rule::expectation => parse_expectation(pair),
                    Rule::heredoc_expectation => parse_heredoc_expectation(pair),
                    rule => unreachable!("unexpected rule in multi_assert: {rule:?}"),
                })
                .collect::<Result<Vec<_>, _>>()
        }
        Rule::empty_composition_body => Ok(vec![]),
        rule => unreachable!("unexpected rule in expectation body: {rule:?}"),
    }
}

fn parse_expectation(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // expectation = { exit_exp | stdout_exp | stderr_exp | file_exp | dir_exp | logical_composition }
    let inner = pair
        .into_inner()
        .next()
        .expect("expectation must have inner rule");

    match inner.as_rule() {
        Rule::exit_exp => parse_exit_exp(inner),
        Rule::stdout_exp => parse_output_exp(inner, true),
        Rule::stderr_exp => parse_output_exp(inner, false),
        Rule::file_exp => parse_file_exp(inner),
        Rule::dir_exp => parse_dir_exp(inner),
        Rule::logical_composition => parse_logical_composition(inner),
        rule => unreachable!("unexpected rule in expectation: {rule:?}"),
    }
}

fn parse_logical_composition(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // logical_composition = { not_block | all_block | any_block }
    let block = pair
        .into_inner()
        .next()
        .expect("logical_composition must have a variant");
    let line = block.line_col().0;

    let operator = match block.as_rule() {
        Rule::not_block => LogicalOperator::Not,
        Rule::all_block => LogicalOperator::All,
        Rule::any_block => LogicalOperator::Any,
        rule => unreachable!("unexpected rule in logical_composition: {rule:?}"),
    };

    // not_block / all_block / any_block = { "<kw>" ~ ws* ~ "{" ~ (single_assert | multi_assert | empty_composition_body) ~ ws* ~ "}" }
    let body = block
        .into_inner()
        .next()
        .expect("composition block must have a body");
    let children = parse_expectation_body(body)?;

    if children.is_empty() {
        return Err(ParseError::EmptyLogicalCompositionBlock { line, operator });
    }

    let logical =
        LogicalExpectation::new(operator, children).expect("checked non-empty children above");
    Ok(Expectation::Logical(logical))
}

fn parse_exit_exp(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // exit_exp = { "exit" ~ ws+ ~ exit_code }
    // exit_code = @{ ASCII_DIGIT+ }
    let operand = pair
        .into_inner()
        .next()
        .expect("exit_exp must have exit_operand")
        .into_inner()
        .next()
        .expect("exit_operand must have a value");
    if operand.as_rule() == Rule::binding_reference {
        let (line, column) = operand.line_col();
        let range = operand.as_span();
        let span = LocatedSpan {
            start: range.start(),
            end: range.end(),
            line,
            column,
        };
        let name = operand
            .into_inner()
            .next()
            .expect("binding_reference must have an identifier")
            .as_str()
            .to_string();
        if !valid_binding_identifier(&name) {
            return Err(ParseError::InvalidBindingIdentifier { name, span });
        }
        return Err(ParseError::BindingTypeMismatch {
            name,
            span,
            expected: "ExitCode",
        });
    }
    let code_pair = operand;
    let line = code_pair.line_col().0;
    let code_str = code_pair.as_str();

    let code = code_str.parse::<u64>().unwrap_or(u64::MAX);
    if code > 255 {
        return Err(ParseError::InvalidExitCode {
            line,
            value: code_str.to_string(),
        });
    }

    Ok(Expectation::Exit(ExitExpectation {
        expected: code as u8,
    }))
}

fn parse_output_exp(
    pair: pest::iterators::Pair<Rule>,
    is_stdout: bool,
) -> Result<Expectation, ParseError> {
    // stdout_exp = { "stdout" ~ ws+ ~ output_matcher }
    // stderr_exp = { "stderr" ~ ws+ ~ output_matcher }
    // output_matcher = _{ text_expectation | bytes_expectation | output_empty }
    let matcher = pair
        .into_inner()
        .next()
        .expect("output_exp must have a matcher");

    if matcher.as_rule() == Rule::output_empty {
        let exp = OutputExpectation {
            matcher: OutputMatcher::Empty,
        };
        return Ok(if is_stdout {
            Expectation::Stdout(exp)
        } else {
            Expectation::Stderr(exp)
        });
    }

    let (subject, positions) = if is_stdout {
        (Subject::Stdout, &STDOUT_POSITIONS)
    } else {
        (Subject::Stderr, &STDERR_POSITIONS)
    };
    Ok(Expectation::Represented(RepresentedExpectation {
        subject,
        expectation: parse_representation_expectation(matcher, positions)?,
    }))
}

fn parse_file_exp(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // file_exp = { "file" ~ ws+ ~ value_literal ~ ws+ ~ file_predicate }
    let mut inner = pair.into_inner();
    let path = parse_file_subject(inner.next().expect("file_exp must have a path"))?;
    // file_predicate = _{ text_expectation | bytes_expectation | file_exists }
    let predicate = inner.next().expect("file_exp must have a predicate");

    if predicate.as_rule() == Rule::file_exists {
        return Ok(Expectation::File(FileExpectation {
            path,
            matcher: FileMatcher::Exists,
        }));
    }
    Ok(Expectation::Represented(RepresentedExpectation {
        subject: Subject::File(path),
        expectation: parse_representation_expectation(predicate, &FILE_POSITIONS)?,
    }))
}

fn parse_file_subject(pair: pest::iterators::Pair<Rule>) -> Result<String, ParseError> {
    parse_value_literal(pair).expect_kind(RequiredKind::WorkspacePath, "`file` checkpoint subject")
}

/// Parses the `<representation> <operation> <expected>` part shared by every
/// subject.
fn parse_representation_expectation(
    pair: pest::iterators::Pair<Rule>,
    positions: &ExpectedPositions,
) -> Result<RepresentationExpectation, ParseError> {
    // text_expectation  = { "text" ~ ws+ ~ (text_equals | text_contains) }
    // bytes_expectation = { "bytes" ~ ws+ ~ bytes_equals }
    let operation = pair
        .into_inner()
        .next()
        .expect("a representation must have an operation");
    let rule = operation.as_rule();
    let expected = operation
        .into_inner()
        .next()
        .expect("an operation must have an expected value");

    Ok(match rule {
        Rule::text_equals => RepresentationExpectation::Text(TextOperation::Equals(
            parse_inline_text_value_expression(expected, positions.text_equals)?,
        )),
        Rule::text_contains => RepresentationExpectation::Text(TextOperation::Contains(
            parse_inline_text_value_expression(expected, positions.text_contains)?,
        )),
        Rule::bytes_equals => RepresentationExpectation::Bytes(BytesOperation::Equals(
            parse_file_contents_reference(expected, positions.bytes_equals)?,
        )),
        rule => unreachable!("unexpected operation rule: {rule:?}"),
    })
}

/// Parses the heredoc-literal form of a `text` expectation, reachable only
/// through `multi_assert` (see `heredoc_assertion_line` in the grammar).
fn parse_heredoc_expectation(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // heredoc_expectation = { stdout_heredoc_exp | stderr_heredoc_exp | file_heredoc_exp }
    let expectation = pair
        .into_inner()
        .next()
        .expect("heredoc_expectation must have inner rule");
    let rule = expectation.as_rule();
    let mut inner = expectation.into_inner();
    let subject = match rule {
        Rule::stdout_heredoc_exp => Subject::Stdout,
        Rule::stderr_heredoc_exp => Subject::Stderr,
        Rule::file_heredoc_exp => Subject::File(parse_file_subject(
            inner.next().expect("file_heredoc_exp must have a path"),
        )?),
        rule => unreachable!("unexpected rule in heredoc_expectation: {rule:?}"),
    };

    // text_heredoc_expectation = { "text" ~ ws+ ~ (text_equals_heredoc | text_contains_heredoc) }
    let operation = inner
        .next()
        .expect("a heredoc expectation must have a text_heredoc_expectation")
        .into_inner()
        .next()
        .expect("text_heredoc_expectation must have an operation");
    let operation_rule = operation.as_rule();
    let expected = parse_heredoc_text_value_expression(
        operation
            .into_inner()
            .next()
            .expect("a heredoc operation must have a heredoc_text_value_expression"),
    )?;
    let operation = match operation_rule {
        Rule::text_equals_heredoc => TextOperation::Equals(expected),
        Rule::text_contains_heredoc => TextOperation::Contains(expected),
        rule => unreachable!("unexpected rule in text_heredoc_expectation: {rule:?}"),
    };
    Ok(Expectation::Represented(RepresentedExpectation {
        subject,
        expectation: RepresentationExpectation::Text(operation),
    }))
}

fn parse_dir_exp(pair: pest::iterators::Pair<Rule>) -> Result<Expectation, ParseError> {
    // dir_exp = { "dir" ~ ws+ ~ value_literal ~ ws+ ~ dir_predicate }
    let mut inner = pair.into_inner();
    let path_pair = inner.next().expect("dir_exp must have a path");
    let path = parse_value_literal(path_pair)
        .expect_kind(RequiredKind::WorkspacePath, "`dir` checkpoint subject")?;

    let predicate_pair = inner.next().expect("dir_exp must have a predicate");
    // dir_predicate = { dir_contains | dir_exists }
    let predicate = predicate_pair
        .into_inner()
        .next()
        .expect("dir_predicate must have a variant");

    let matcher = match predicate.as_rule() {
        Rule::dir_exists => DirMatcher::Exists,
        Rule::dir_contains => {
            // dir_contains = { "contains" ~ ws+ ~ value_literal }
            let literal_pair = predicate
                .into_inner()
                .next()
                .expect("dir_contains must have value_literal");
            let name = parse_value_literal(literal_pair)
                .expect_kind(RequiredKind::StringLiteral, "`dir contains` entry name")?;
            DirMatcher::Contains(name)
        }
        rule => unreachable!("unexpected rule in dir_predicate: {rule:?}"),
    };

    Ok(Expectation::Dir(DirExpectation { path, matcher }))
}
