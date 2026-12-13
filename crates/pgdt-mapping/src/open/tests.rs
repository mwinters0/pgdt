//! What a pass's recorder of an `INSERT` run reads ([`OpenRun`]).

use std::sync::Arc;

use pgdt_dump::{RunRow, RunStart, RunTuple};
use pgdt_model::{FileLine, PostgresInvalidValues, StandardStrings};

use super::*;
use crate::statistics::request::StatisticsRequest;

mod pieces;

/// **A run's recorder says, as it opens, whether it reads the run's rows**
/// (`docs/design/decisions.md`, "D193"): a parse at the metadata level reads
/// none, so its scanner checks each and writes none; a parse at the data
/// level, a strict one at either level and a query's census each read them;
/// and nothing is said at a later tuple.
#[test]
fn a_run_s_recorder_says_as_it_opens_whether_it_reads_the_run_s_rows() {
    let start = RunStart {
        schema: Some("public".into()),
        table: "t".into(),
        offset: 0,
        line: FileLine::FIRST,
        strings: StandardStrings::On,
    };
    let tuple = RunTuple { offset: 0, end: 3, index: 0, place: 0 };
    let row = RunRow { raw: b"1", fields: &[1], refused: &[], vertical_tab: None };
    let reads = |pass: Pass<'_>| {
        let mut run = OpenRun::new(&start, &Position::in_file(0));
        let open = |header: &BlockHeader, at| open(header, at, None, None, Policy::Maps(pass));
        let opened = run.tuple(&tuple, Ok(row), || Some(vec!["id".into()]), open);
        let again = run.tuple(&tuple, Ok(row), || None, |_, _| unreachable!("opened once"));
        assert_eq!(again, None, "said once, as it opens");
        opened
    };
    let account = Arc::default();
    let parse = |request, invalid| Pass::Parse(Gathering { request, account: &account, invalid });
    let (metadata, data) = (&StatisticsRequest::METADATA, &StatisticsRequest::DATA);
    let (default, strict) = (PostgresInvalidValues::Default, PostgresInvalidValues::Strict);
    assert_eq!(reads(parse(metadata, default)), Some(false), "a metadata-level parse");
    assert_eq!(reads(parse(data, default)), Some(true), "a data-level parse");
    assert_eq!(reads(parse(metadata, strict)), Some(true), "a strict parse");
    assert_eq!(reads(Pass::Query), Some(true), "a query's census");
}
