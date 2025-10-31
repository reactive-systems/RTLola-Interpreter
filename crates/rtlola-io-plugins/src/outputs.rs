#[cfg(feature = "byte_plugin")]
pub mod byte_plugin;
#[cfg(feature = "csv_plugin")]
pub mod csv_plugin;
#[cfg(feature = "json_plugin")]
pub mod json_plugin;
#[cfg(feature = "log_printer")]
pub mod log_printer;
#[cfg(feature = "statistics_plugin")]
pub mod statistics_plugin;

pub mod factory;

use crate::time::TimeRepresentation;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::error::Error;
use std::io::Write;
use std::marker::PhantomData;
use std::ops::Deref;

use itertools::Itertools;
use rtlola_frontend::mir::{InputReference, OutputReference, StreamReference, TriggerReference};
use rtlola_frontend::tag_parser::verbosity_parser::{
    DebugParser, StreamVerbosity, VerbosityParser,
};
use rtlola_frontend::tag_parser::TagValidator;
use rtlola_frontend::{RtLolaError, RtLolaMir};
#[cfg(feature = "serde")]
use serde::Serialize;

use std::fmt::{Debug, Display, Formatter};

use crate::outputs::factory::{NewVerdictFactory, VerdictFactory};
use crate::time::OutputTimeRepresentation;
use crate::value::Value;
use crate::CondSerialize;

/// Represents the monitor state from the concrete monitor implementation
/// that the verdicts are derived from
pub trait RawVerdict {}

/**
    Provides the functionality to generate a snapshot of the streams values.
*/
pub trait VerdictRepresentation: CondSerialize + Sized + Send {
    /// The corresponding tracer for this verdict
    type Tracer: Tracer;

    /// Creates a snapshot of the streams values.
    fn create<RV: Into<Self>>(data: RV) -> Self {
        data.into()
    }

    /// Creates a snapshot of the streams values including tracing data.
    fn with_tracer(self, _tracer: Self::Tracer) -> Self {
        self
    }

    /// Returns whether the verdict is empty. I.e. it doesn't contain any information.
    fn is_empty(&self) -> bool;
}

impl VerdictRepresentation for TotalIncremental {
    type Tracer = NoTracer;
    fn is_empty(&self) -> bool {
        self.inputs.is_empty() && self.outputs.is_empty() && self.trigger.is_empty()
    }
}

impl VerdictRepresentation for Total {
    type Tracer = NoTracer;
    fn is_empty(&self) -> bool {
        self.inputs.is_empty()
            && self.parameterized_outputs.is_empty()
            && self.unparameterized_outputs.is_empty()
    }
}

impl VerdictRepresentation for Incremental {
    type Tracer = NoTracer;
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl VerdictRepresentation for TriggerMessages {
    type Tracer = NoTracer;
    fn is_empty(&self) -> bool {
        Vec::is_empty(self)
    }
}

/**
Provides the functionality to collect additional tracing data during evaluation.
The 'start' methods are guaranteed to be called before the 'end' method, while either both or none of them are called.
 */
pub trait Tracer: Default + Clone + Debug + Send + 'static {
    /// This method is invoked at the start of event parsing
    fn parse_start(&mut self) {}
    /// This method is invoked at the end of event parsing
    fn parse_end(&mut self) {}

    /// This method is invoked at the start of the evaluation cycle.
    fn eval_start(&mut self) {}
    /// This method is invoked at the end of the evaluation cycle.
    fn eval_end(&mut self) {}

    /// This method is invoked at the start of the spawn evaluation of stream `output`
    fn spawn_start(&mut self, _output: OutputReference) {}
    /// This method is invoked at the end of the spawn evaluation of stream `output`
    fn spawn_end(&mut self, _output: OutputReference) {}

    /// This method is invoked at the start of the evaluation of stream `output`
    fn instance_eval_start(&mut self, _output: OutputReference, _instance: &[Value]) {}
    /// This method is invoked at the end of the evaluation of stream `output`
    fn instance_eval_end(&mut self, _output: OutputReference, _instance: &[Value]) {}

    /// This method is invoked at the start of the close evaluation of stream `output`
    fn close_start(&mut self, _output: OutputReference, _instance: &[Value]) {}
    /// This method is invoked at the end of the close evaluation of stream `output`
    fn close_end(&mut self, _output: OutputReference, _instance: &[Value]) {}
}

/// This tracer provides no tracing data at all and serves as a default value.
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTracer {}
impl Tracer for NoTracer {}

/// A generic VerdictRepresentation suitable to use with any tracer.
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone)]
pub struct TracingVerdict<T: Tracer, V> {
    /// The contained tracing information.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub tracer: T,
    /// The verdict given in the chosen VerdictRepresentation
    pub verdict: V,
}

impl<V: VerdictRepresentation, T: Tracer> VerdictRepresentation for TracingVerdict<T, V> {
    type Tracer = T;
    fn is_empty(&self) -> bool {
        self.verdict.is_empty()
    }

    fn with_tracer(self, tracer: T) -> TracingVerdict<T, V> {
        let Self { tracer: _, verdict } = self;
        Self { tracer, verdict }
    }
}

impl<RV: RawVerdict, T: Tracer, V: VerdictRepresentation> From<RV> for TracingVerdict<T, V>
where
    RV: Into<V>,
{
    fn from(value: RV) -> Self {
        Self {
            tracer: T::default(),
            verdict: value.into(),
        }
    }
}

/// A type representing the parameters of a stream.
/// If a stream is not dynamically created it defaults to `None`.
/// If a stream is dynamically created but does not have parameters it defaults to `Some(vec![])`
pub type Parameters = Option<Vec<Value>>;

/// A stream instance. First element represents the parameter values of the instance, the second element the value of the instance.
pub type Instance = (Parameters, Option<Value>);

/// An enum representing a change in the monitor.
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum Change {
    /// Indicates that a new instance of a stream was created with the given values as parameters.
    Spawn(Vec<Value>),
    /// Indicates that an instance got a new value. The instance is identified through the given [Parameters].
    Value(Parameters, Value),
    /// Indicates that an instance was closed. The given values are the parameters of the closed instance.
    Close(Vec<Value>),
}

impl Display for Change {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Spawn(para) => write!(f, "Spawn<{}>", para.iter().join(", ")),
            Change::Close(para) => write!(f, "Close<{}>", para.iter().join(", ")),
            Change::Value(para, value) => match para {
                Some(para) => write!(f, "Instance<{}> = {}", para.iter().join(", "), value),
                None => write!(f, "Value = {}", value),
            },
        }
    }
}

/**
    Represents the changes of the monitor state. Each element represents a set of [Change]s of a specific output stream.
*/
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(Serialize))]
pub struct Incremental(pub Vec<(OutputReference, Vec<Change>)>);

impl Deref for Incremental {
    type Target = Vec<(OutputReference, Vec<Change>)>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Incremental {
    /// Returns the output vector with sorted output references
    pub fn sorted(&self) -> Vec<(OutputReference, Vec<&Change>)> {
        self.0
            .iter()
            .sorted_by(|lhs, rhs| lhs.0.cmp(&rhs.0))
            .map(|(i, v)| (*i, v.iter().sorted().collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    }
}

impl PartialEq for Incremental {
    fn eq(&self, other: &Self) -> bool {
        self.sorted() == other.sorted()
    }
}

impl Eq for Incremental {}

/**
Represents the changes of the monitor state divided into inputs, outputs and trigger.
Changes of output streams are represented by a set of [Change]s.
A change of an input is represented by its new [Value].
A change of a trigger is represented by its [TriggerReference].

Note: Only streams that actually changed are included in the collections.
 */
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone)]
pub struct TotalIncremental {
    /// The set of changed inputs.
    pub inputs: Vec<(InputReference, Value)>,
    /// The set of changed outputs.
    pub outputs: Vec<(OutputReference, Vec<Change>)>,
    /// The set of changed triggers. I.e. all triggers that were activated.
    pub trigger: Vec<TriggerReference>,
}

impl PartialEq for TotalIncremental {
    fn eq(&self, other: &Self) -> bool {
        self.sorted_inputs() == other.sorted_inputs()
            && self.sorted_outputs() == other.sorted_outputs()
    }
}

impl Eq for TotalIncremental {}

impl TotalIncremental {
    /// Returns the input vector with sorted inputreferences
    pub fn sorted_inputs(&self) -> Vec<(InputReference, &Value)> {
        self.inputs
            .iter()
            .sorted_by(|lhs, rhs| lhs.0.cmp(&rhs.0))
            .map(|(i, v)| (*i, v))
            .collect::<Vec<_>>()
    }

    /// Returns the output vector with sorted outputreferences
    pub fn sorted_outputs(&self) -> Vec<(OutputReference, Vec<&Change>)> {
        self.outputs
            .iter()
            .sorted_by(|lhs, rhs| lhs.0.cmp(&rhs.0))
            .map(|(i, v)| (*i, v.iter().sorted().collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    }
}

impl Total {
    /// Sorts the instances in the verdict
    pub fn sort(self) -> Self {
        let Total {
            inputs,
            unparameterized_outputs,
            mut parameterized_outputs,
        } = self;
        parameterized_outputs.iter_mut().for_each(|s| s.sort());
        Total {
            inputs,
            unparameterized_outputs,
            parameterized_outputs,
        }
    }
}

/**
    Represents a snapshot of the monitor state containing the current value of each output and input stream.
*/
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Total {
    /// The ith value in this vector is the current value of the ith input stream.
    pub inputs: Vec<Option<Value>>,

    /// The ith value in this vector is the vector of instances of the ith unparameterized output stream.
    pub unparameterized_outputs: Vec<Option<Value>>,

    /// The ith value in this vector is the vector of instances of the ith parameterized output stream.
    /// If the stream has no instance yet, this vector is empty. If a stream is not parameterized, the vector will always be of size 1.
    pub parameterized_outputs: Vec<Vec<Instance>>,
}

/**
    Represents the index and the formatted message of all violated triggers.
*/
pub type TriggerMessages = Vec<(OutputReference, Parameters, String)>;

/**
    The [Verdicts] struct represents the verdict of the API.

    It contains the output of the periodic streams with the `timed` field and the output of the event-based streams with `event`.
    The field `timed` is a vector, containing all updates of periodic streams since the last event.
*/
#[cfg_attr(feature = "serde", derive(Serialize))]
#[derive(Debug, Clone)]
pub struct Verdicts<V, VerdictTime: OutputTimeRepresentation> {
    /// All verdicts caused by timed streams given at each deadline that occurred.
    pub timed: Vec<(VerdictTime::InnerTime, V)>,
    /// The verdict that resulted from evaluation the event.
    pub event: V,
    /// The time of the event.
    pub ts: VerdictTime::InnerTime,
}

impl<V: Eq, VerdictTime: OutputTimeRepresentation> PartialEq for Verdicts<V, VerdictTime>
where
    VerdictTime::InnerTime: Eq,
{
    fn eq(&self, other: &Self) -> bool {
        self.timed == other.timed && self.event == other.event && self.ts == other.ts
    }
}

impl<V: Eq, VerdictTime: OutputTimeRepresentation> Eq for Verdicts<V, VerdictTime> where
    VerdictTime::InnerTime: Eq
{
}

/// Struct for a generic factory returning the monitor output
#[derive(Debug)]
pub struct VerdictRepresentationFactory<MonitorOutput, OutputTime: OutputTimeRepresentation> {
    phantom: PhantomData<(MonitorOutput, OutputTime)>,
}

impl<MonitorOutput, OutputTime: OutputTimeRepresentation> Default
    for VerdictRepresentationFactory<MonitorOutput, OutputTime>
{
    fn default() -> Self {
        Self {
            phantom: Default::default(),
        }
    }
}

impl<MonitorOutput, OutputTime: OutputTimeRepresentation> VerdictFactory<MonitorOutput, OutputTime>
    for VerdictRepresentationFactory<MonitorOutput, OutputTime>
{
    type Error = Infallible;
    type Record = (MonitorOutput, OutputTime::InnerTime);

    fn get_verdict(
        &mut self,
        rec: MonitorOutput,
        ts: OutputTime::InnerTime,
    ) -> Result<Self::Record, Self::Error> {
        Ok((rec, ts))
    }
}

impl<MonitorOutput, OutputTime: OutputTimeRepresentation>
    NewVerdictFactory<MonitorOutput, OutputTime>
    for VerdictRepresentationFactory<MonitorOutput, OutputTime>
{
    type CreationData = ();
    type CreationError = Infallible;

    fn new(_ir: &RtLolaMir, _data: Self::CreationData) -> Result<Self, Self::Error> {
        Ok(Self {
            phantom: Default::default(),
        })
    }
}

/// The main trait that has to be implemented by an output plugin
pub trait VerdictsSink<V, T: OutputTimeRepresentation> {
    /// Error Type of a [VerdictsSink] implementation
    type Error: Error + 'static;
    /// Return Type of a [VerdictsSink] implementation
    type Return;
    /// Factory Type to convert the monitor output to the required representation
    type Factory: VerdictFactory<V, T>;

    /// Defines how the verdicts of the monitor needs to be handled
    fn sink_verdicts(
        &mut self,
        verdicts: Verdicts<V, T>,
    ) -> Result<
        Vec<Self::Return>,
        VerdictSinkError<Self::Error, <Self::Factory as VerdictFactory<V, T>>::Error>,
    > {
        let Verdicts {
            timed, event, ts, ..
        } = verdicts;
        timed
            .into_iter()
            .chain(vec![(ts, event)])
            .map(|(ts, verdict)| self.sink_verdict(ts, verdict))
            .collect::<Result<Vec<_>, _>>()
    }
    /// Defines how one verdict of the monitor needs to be handled, timed and event-based
    fn sink_verdict(
        &mut self,
        ts: <T as TimeRepresentation>::InnerTime,
        verdict: V,
    ) -> Result<
        Self::Return,
        VerdictSinkError<Self::Error, <Self::Factory as VerdictFactory<V, T>>::Error>,
    > {
        let verdict = self
            .factory()
            .get_verdict(verdict, ts)
            .map_err(VerdictSinkError::Factory)?;
        self.sink(verdict).map_err(VerdictSinkError::Sink)
    }

    /// Function to dispatch the converted verdict to the sink
    fn sink(
        &mut self,
        verdict: <Self::Factory as VerdictFactory<V, T>>::Record,
    ) -> Result<Self::Return, Self::Error>;

    /// Function to return a reference to the Verdictfactory
    fn factory(&mut self) -> &mut Self::Factory;
}

#[derive(Debug)]
/// A generic Error to be used by [VerdictFactory]s
pub enum VerdictSinkError<SinkError: Error + 'static, FactoryError: Error + 'static> {
    #[allow(missing_docs)]
    Sink(SinkError),
    #[allow(missing_docs)]
    Factory(FactoryError),
}

impl<SinkError: Error, FactoryError: Error> Display for VerdictSinkError<SinkError, FactoryError> {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            VerdictSinkError::Sink(e) => write!(f, "{}", e),
            VerdictSinkError::Factory(e) => write!(f, "{}", e),
        }
    }
}

impl<SinkError: Error, FactoryError: Error> Error for VerdictSinkError<SinkError, FactoryError> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            VerdictSinkError::Sink(e) => Some(e),
            VerdictSinkError::Factory(e) => Some(e),
        }
    }
}

/// Generic VerdictSink that accepts verdicts as bytes and writes them to a Writer.
#[derive(Debug)]
pub struct ByteSink<
    W: Write,
    Factory: VerdictFactory<MonitorOutput, OutputTime, Record = Verdict>,
    MonitorOutput,
    OutputTime: OutputTimeRepresentation,
    Verdict: Into<Vec<u8>>,
> {
    factory: Factory,
    writer: W,
    output: PhantomData<MonitorOutput>,
    time: PhantomData<OutputTime>,
}
impl<
        W: Write,
        Factory: VerdictFactory<MonitorOutput, OutputTime, Record = Verdict>,
        MonitorOutput,
        OutputTime: OutputTimeRepresentation,
        Verdict: Into<Vec<u8>>,
    > ByteSink<W, Factory, MonitorOutput, OutputTime, Verdict>
{
    /// Create a new [ByteSink] that receives bytes and forwards them to a writer
    pub fn new(writer: W, factory: Factory) -> Self {
        Self {
            factory,
            writer,
            output: PhantomData,
            time: PhantomData,
        }
    }
}

impl<
        W: Write,
        Factory: VerdictFactory<MonitorOutput, OutputTime, Record = Verdict>,
        MonitorOutput,
        OutputTime: OutputTimeRepresentation,
        Verdict: Into<Vec<u8>>,
    > VerdictsSink<MonitorOutput, OutputTime>
    for ByteSink<W, Factory, MonitorOutput, OutputTime, Verdict>
{
    type Error = std::io::Error;
    type Factory = Factory;
    type Return = ();

    fn sink(&mut self, verdict: Verdict) -> Result<Self::Return, Self::Error> {
        let bytes: Vec<u8> = verdict.into();
        self.writer.write_all(&bytes[..])?;
        self.writer.flush()?;
        Ok(())
    }

    fn factory(&mut self) -> &mut Self::Factory {
        &mut self.factory
    }
}

/// A sink implementation that is completely discarding the verdicts
#[derive(Copy, Clone, Debug)]
pub struct DiscardSink<O: OutputTimeRepresentation, V, F: VerdictFactory<V, O>> {
    factory: F,
    _phantom: PhantomData<(O, V)>,
}

impl<O: OutputTimeRepresentation, V, F: VerdictFactory<V, O, Record = ()>> DiscardSink<O, V, F> {
    /// Creates a new [DiscardSink] for a factory that returns `()` as a verdict.
    pub fn new(factory: F) -> Self {
        Self {
            factory,
            _phantom: Default::default(),
        }
    }
}

impl<O: OutputTimeRepresentation, V> Default for DiscardSink<O, V, EmptyFactory> {
    fn default() -> Self {
        Self::new(EmptyFactory)
    }
}

impl<O: OutputTimeRepresentation, V, F: VerdictFactory<V, O>> VerdictsSink<V, O>
    for DiscardSink<O, V, F>
{
    type Error = Infallible;
    type Factory = F;
    type Return = ();

    fn sink(
        &mut self,
        _verdict: <Self::Factory as VerdictFactory<V, O>>::Record,
    ) -> Result<Self::Return, Self::Error> {
        Ok(())
    }

    fn factory(&mut self) -> &mut Self::Factory {
        &mut self.factory
    }
}

/// A factory implementation that does nothing
#[derive(Default, Copy, Clone, Debug)]
pub struct EmptyFactory;

impl<V, O: OutputTimeRepresentation> VerdictFactory<V, O> for EmptyFactory {
    type Error = Infallible;
    type Record = ();

    fn get_verdict(&mut self, _rec: V, _ts: O::InnerTime) -> Result<Self::Record, Self::Error> {
        Ok(())
    }
}

impl<V, O: OutputTimeRepresentation> NewVerdictFactory<V, O> for EmptyFactory {
    type CreationData = ();
    type CreationError = Infallible;

    fn new(_ir: &RtLolaMir, _data: Self::CreationData) -> Result<Self, Self::Error> {
        Ok(Self)
    }
}

/// Represents the verbosity and debug configuration of the streams in the specification to be used with the output plugins.
#[derive(Debug, Clone)]
pub struct VerbosityAnnotations {
    stream_verbosity: HashMap<StreamReference, StreamVerbosity>,
    debug_streams: HashSet<StreamReference>,
}

impl VerbosityAnnotations {
    /// Parses the annotated tags in the specification to build the [CliAnnotations]
    pub fn new(ir: &RtLolaMir) -> Result<VerbosityAnnotations, RtLolaError> {
        let verbosity_parser = VerbosityParser;
        let debug_parser = DebugParser;

        let stream_verbosity_tags = ir.parse_tags(verbosity_parser)?;
        let stream_verbosity = ir
            .all_streams()
            .map(|sr| (sr, *stream_verbosity_tags.local_tags(sr).unwrap()))
            .collect();
        let debug_tags = ir.parse_tags(debug_parser)?;
        let debug_streams = ir
            .all_streams()
            .filter(|sr| *debug_tags.local_tags(*sr).unwrap())
            .collect();

        Ok(Self {
            stream_verbosity,
            debug_streams,
        })
    }

    /// Parses the annotated tags in the specification and additionally mark all streams in `debug_streams` as debug.
    pub fn new_with_debug(
        ir: &RtLolaMir,
        debug_streams: &[String],
    ) -> Result<VerbosityAnnotations, RtLolaError> {
        let annotations = Self::new(ir)?;
        let debug_streams = debug_streams
            .iter()
            .map(|sname| {
                ir.get_stream_by_name(sname.as_str())
                    .ok_or_else(|| {
                        format!(
                            "stream {sname} marked for debugging, but not found in specification"
                        )
                    })
                    .map(|stream| stream.as_stream_ref())
            })
            .collect::<Result<Vec<_>, String>>()
            .unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
        Ok(annotations.add_debug_streams(&debug_streams))
    }

    /// Returns the tag parsers applied by the [Self::new] call
    pub fn parsers<'a>() -> &'a [&'a dyn TagValidator] {
        &[&VerbosityParser, &DebugParser]
    }

    /// Mark a set of streams as additional debug streams
    pub fn add_debug_streams(mut self, stream: &[StreamReference]) -> Self {
        self.debug_streams.extend(stream);
        self
    }

    /// Returns the verbosity for the given stream
    pub fn verbosity(&self, sr: StreamReference) -> StreamVerbosity {
        *self.stream_verbosity.get(&sr).unwrap()
    }

    /// Returns whether the given stream is marked as debug
    pub fn debug(&self, sr: StreamReference) -> bool {
        self.debug_streams.contains(&sr)
    }
}
