use std::{error::Error, io::stdout};

use rtlola_interpreter::ConfigBuilder;
use rtlola_io_plugins::{
    inputs::{
        EventSource,
        csv_plugin::{CsvEventSource, CsvInputSourceKind, CsvRecord},
    },
    outputs::{
        TotalIncremental, VerbosityAnnotations, VerdictsSink,
        csv_plugin::{CsvVerbosity, CsvVerdictSink},
    },
    time::AbsoluteFloat,
};

fn main() -> Result<(), Box<dyn Error + 'static>> {
    let ir = rtlola_frontend::parse(&rtlola_frontend::ParserConfig::for_string(
        "input a : UInt64".into(),
    ))?;
    let mut event_source = CsvEventSource::<AbsoluteFloat>::setup(
        None,
        CsvInputSourceKind::File("trace.csv".into()),
        &ir,
    )?;
    let mut monitor = ConfigBuilder::new()
        .with_ir(ir)
        .offline::<AbsoluteFloat>()
        .with_mapped_events::<CsvRecord>()
        .with_verdict::<TotalIncremental>()
        .output_time::<AbsoluteFloat>()
        .monitor_with_data(event_source.init_data()?)?;
    let annotations = VerbosityAnnotations::new(monitor.ir())?;
    let mut verdict_sink = CsvVerdictSink::<AbsoluteFloat, _>::for_verbosity(
        monitor.ir(),
        stdout(),
        CsvVerbosity::Public,
        annotations,
    )?;

    while let Some((ev, ts)) = event_source.next_event()? {
        let verdicts = monitor.accept_event(ev, ts)?;
        verdict_sink.sink_verdicts(verdicts)?;
    }
    Ok(())
}
