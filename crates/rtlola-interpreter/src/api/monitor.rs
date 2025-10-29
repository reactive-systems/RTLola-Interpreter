//! The [Monitor] is the single threaded version of the API.
//! Consequently deadlines of timed streams are only evaluated with a new event.
//! Hence this API is more suitable for offline monitoring or embedded scenarios.
//!
//! The [Monitor] is parameterized over its input and output method.
//! The preferred method to create an API is using the [ConfigBuilder](crate::ConfigBuilder) and the [monitor](crate::ConfigBuilder::monitor) method.
//!
//! # Input Method
//! An input method has to implement the [EventFactory](crate::input::EventFactory) trait. Out of the box two different methods are provided:
//! * [ArrayFactory](crate::input::ArrayFactory): Provides a basic input method for anything that already is an [Event] or that can be transformed into one using `TryInto<[Value]>`.
//! * [MappedFactory](crate::input::MappedFactory): Is a more elaborate input method. It allows to provide a custom data structure to the monitor as an event, as long as it implements the [InputMap](crate::input::InputMap) trait.
//!   If implemented this trait provides functionality to generate a new value for any input stream from the data structure.
//!
//! # Output Method
//! The [Monitor] can provide output with a varying level of detail captured by the [VerdictRepresentation] trait. The different output formats are:
//! * [Incremental]: For each processed event a condensed list of monitor state changes is provided.
//! * [Total]: For each event a complete snapshot of the current monitor state is returned
//! * [TotalIncremental](crate::monitor::TotalIncremental): For each processed event a complete list of monitor state changes is provided
//! * [TriggerMessages]: For each event a list of violated triggers with their description is produced.
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

use rtlola_frontend::mir::{InputReference, OutputReference, RtLolaMir, Type};
use rtlola_io_plugins::inputs::{EventFactory, EventFactoryError};
use rtlola_io_plugins::outputs::{
    Incremental, Total, TotalIncremental, Tracer, TriggerMessages, VerdictRepresentation, Verdicts,
};

use crate::config::{Config, ExecutionMode};
use crate::evaluator::{Evaluator, EvaluatorData};
use crate::schedule::DynamicSchedule;
use crate::schedule::schedule_manager::ScheduleManager;
use rtlola_io_plugins::time::{OutputTimeRepresentation, RelativeFloat, Time, TimeRepresentation};

/**
The Monitor is the central object exposed by the API.

The [Monitor] accepts new events and computes streams.
It can compute event-based streams based on new events through `accept_event`.
It can also simply advance periodic streams up to a given timestamp through `accept_time`.
The generic argument `Source` implements the [EventFactory] trait describing the input source of the API.
The generic argument `SourceTime` implements the [TimeRepresentation] trait defining the input time format.
The generic argument `Verdict` implements the [VerdictRepresentation] trait describing the output format of the API that is by default [Incremental].
The generic argument `VerdictTime` implements the [TimeRepresentation] trait defining the output time format. It defaults to [RelativeFloat]
 */
#[allow(missing_debug_implementations)]
pub struct Monitor<Source, Mode, Verdict = Incremental, VerdictTime = RelativeFloat>
where
    Source: EventFactory,
    Mode: ExecutionMode,
    Verdict: VerdictRepresentation,
    VerdictTime: OutputTimeRepresentation + 'static,
{
    ir: RtLolaMir,
    eval: Evaluator,

    schedule_manager: ScheduleManager,

    source: Source,

    source_time: Mode::SourceTime,
    output_time: VerdictTime,

    phantom: PhantomData<Verdict>,
}

/// Crate-public interface
impl<Source, Mode, Verdict, VerdictTime> Monitor<Source, Mode, Verdict, VerdictTime>
where
    Source: EventFactory,
    Mode: ExecutionMode,
    Verdict: VerdictRepresentation + for<'a> From<RawVerdict<'a>>,
    VerdictTime: OutputTimeRepresentation,
{
    ///setup
    pub fn setup(
        config: Config<Mode, VerdictTime>,
        setup_data: Source::CreationData,
    ) -> Result<Monitor<Source, Mode, Verdict, VerdictTime>, EventFactoryError> {
        let dyn_schedule = Rc::new(RefCell::new(DynamicSchedule::new()));
        let mut source_time = config.mode.time_representation().clone();
        let mut output_time = VerdictTime::default();

        let st = source_time.init_start_time(config.start_time);
        output_time.set_start_time(st);

        let input_map = config
            .ir
            .inputs
            .iter()
            .map(|i| (i.name.clone(), i.reference))
            .collect();

        let eval_data = EvaluatorData::new(config.ir.clone(), dyn_schedule.clone());

        let time_manager = ScheduleManager::setup(config.ir.clone(), dyn_schedule)
            .expect("Error computing schedule for time-driven streams");

        Ok(Monitor {
            ir: config.ir,
            eval: eval_data.into_evaluator(),

            schedule_manager: time_manager,

            source: Source::new(input_map, setup_data)?,

            source_time,
            output_time,

            phantom: PhantomData,
        })
    }

    fn eval_deadlines(&mut self, ts: Time, only_before: bool) -> Vec<(Time, Verdict)> {
        let mut timed: Vec<(Time, Verdict)> = vec![];
        while self.schedule_manager.get_next_due().is_some() {
            let mut tracer = Verdict::Tracer::default();
            tracer.eval_start();
            let due = self.schedule_manager.get_next_due().unwrap();
            if due > ts || (only_before && due == ts) {
                break;
            }
            let deadline = self.schedule_manager.get_next_deadline(ts);

            self.eval.eval_time_driven_tasks(deadline, due, &mut tracer);
            tracer.eval_end();
            timed.push((
                due,
                Verdict::create(RawVerdict::from(&self.eval)).with_tracer(tracer),
            ))
        }
        timed
    }
}

/// A raw verdict that is transformed into the respective representation
#[allow(missing_debug_implementations)]
#[derive(Clone)]
pub struct RawVerdict<'a> {
    eval: &'a Evaluator,
}

impl<'a> rtlola_io_plugins::outputs::RawVerdict for RawVerdict<'a> {}

impl<'a> From<&'a Evaluator> for RawVerdict<'a> {
    fn from(value: &'a Evaluator) -> Self {
        Self { eval: value }
    }
}

impl<'a> From<RawVerdict<'a>> for TotalIncremental {
    fn from(data: RawVerdict) -> Self {
        let inputs = data.eval.peek_fresh_input();
        let outputs = data.eval.peek_fresh_outputs();
        let trigger = data.eval.peek_violated_triggers();
        Self {
            inputs,
            outputs,
            trigger,
        }
    }
}

impl<'a> From<RawVerdict<'a>> for Incremental {
    fn from(data: RawVerdict) -> Self {
        data.eval.peek_fresh_outputs()
    }
}

impl<'a> From<RawVerdict<'a>> for Total {
    fn from(data: RawVerdict) -> Self {
        Total {
            inputs: data.eval.peek_inputs(),
            unparameterized_outputs: data.eval.peek_unparameterized_outputs(),
            parameterized_outputs: data.eval.peek_parameterized_outputs(),
        }
    }
}

impl<'a> From<RawVerdict<'a>> for TriggerMessages {
    fn from(data: RawVerdict) -> Self {
        data.eval.peek_violated_triggers_messages()
    }
}

/// Public interface
impl<Source, Mode, Verdict, VerdictTime> Monitor<Source, Mode, Verdict, VerdictTime>
where
    Source: EventFactory,
    Mode: ExecutionMode,
    Verdict: VerdictRepresentation + for<'a> From<RawVerdict<'a>>,
    VerdictTime: OutputTimeRepresentation,
{
    /**
    Computes all periodic streams up through the new timestamp and then handles the input event.

    The new event is therefore not seen by periodic streams up through a new timestamp.
    */
    pub fn accept_event(
        &mut self,
        ev: Source::Record,
        ts: <Mode::SourceTime as TimeRepresentation>::InnerTime,
    ) -> Result<Verdicts<Verdict, VerdictTime>, EventFactoryError> {
        let mut tracer = Verdict::Tracer::default();

        tracer.parse_start();
        let ev = self.source.get_event(ev)?;
        tracer.parse_end();
        let ts = self.source_time.convert_from(ts);

        // Evaluate timed streams with due < ts
        let timed = if self.ir.has_time_driven_features() {
            self.eval_deadlines(ts, true)
        } else {
            vec![]
        };

        // Evaluate
        tracer.eval_start();
        self.eval.eval_event(ev.as_slice(), ts, &mut tracer);
        tracer.eval_end();
        let event_change = Verdict::create(RawVerdict::from(&self.eval)).with_tracer(tracer);

        let timed = timed
            .into_iter()
            .map(|(t, v)| (self.output_time.convert_into(t), v))
            .collect();

        Ok(Verdicts::<Verdict, VerdictTime> {
            timed,
            event: event_change,
            ts: self.output_time.convert_into(ts),
        })
    }

    /**
    Computes all periodic streams up through and including the timestamp.
    */
    pub fn accept_time(
        &mut self,
        ts: <Mode::SourceTime as TimeRepresentation>::InnerTime,
    ) -> Vec<(VerdictTime::InnerTime, Verdict)> {
        let ts = self.source_time.convert_from(ts);

        let timed = if self.ir.has_time_driven_features() {
            self.eval_deadlines(ts, false)
        } else {
            vec![]
        };

        timed
            .into_iter()
            .map(|(t, v)| (self.output_time.convert_into(t), v))
            .collect()
    }

    /// Returns the underlying representation of the specification as an [RtLolaMir]
    pub fn ir(&self) -> &RtLolaMir {
        &self.ir
    }

    /**
    Get the name of an input stream based on its [InputReference].

    The reference is valid for the lifetime of the monitor.
    */
    pub fn name_for_input(&self, id: InputReference) -> &str {
        self.ir.inputs[id].name.as_str()
    }

    /**
    Get the name of an output stream based on its [OutputReference].

    The reference is valid for the lifetime of the monitor.
    */
    pub fn name_for_output(&self, id: OutputReference) -> &str {
        self.ir.output(id.sr()).name()
    }

    /**
    Get the [OutputReference] of a trigger based on its index.
    */
    pub fn trigger_stream_index(&self, id: usize) -> OutputReference {
        self.ir.triggers[id].output_reference
    }

    /**
    Get the number of input streams.
    */
    pub fn number_of_input_streams(&self) -> usize {
        self.ir.inputs.len()
    }

    /**
    Get the number of output streams (this includes one output stream for each trigger).
    */
    pub fn number_of_output_streams(&self) -> usize {
        self.ir.unparameterized_outputs.len() + self.ir.parameterized_outputs.len()
    }

    /**
    Get the number of triggers.
    */
    pub fn number_of_triggers(&self) -> usize {
        self.ir.triggers.len()
    }

    /**
    Get the type of an input stream based on its [InputReference].

    The reference is valid for the lifetime of the monitor.
    */
    pub fn type_of_input(&self, id: InputReference) -> &Type {
        &self.ir.inputs[id].ty
    }

    /**
    Get the type of an output stream based on its [OutputReference].

    The reference is valid for the lifetime of the monitor.
    */
    pub fn type_of_output(&self, id: OutputReference) -> &Type {
        &self.ir.output(id.sr()).ty
    }

    /**
    Get the extend rate of an output stream based on its [OutputReference].

    The reference is valid for the lifetime of the monitor.
    */
    pub fn extend_rate_of_output(&self, id: OutputReference) -> Option<Duration> {
        self.ir
            .time_driven
            .iter()
            .find(|time_driven_stream| time_driven_stream.reference.out_ix() == id)
            .map(|time_driven_stream| time_driven_stream.period_in_duration())
    }

    /// Switch [VerdictRepresentation]s of the [Monitor].
    pub fn with_verdict_representation<VR: VerdictRepresentation>(
        self,
    ) -> Monitor<Source, Mode, VR, VerdictTime> {
        let Monitor {
            ir,
            eval,
            schedule_manager: time_manager,
            source_time,
            source,
            output_time,
            phantom: _,
        } = self;
        Monitor {
            ir,
            eval,
            schedule_manager: time_manager,
            source_time,
            source,
            output_time,
            phantom: PhantomData,
        }
    }
}

#[cfg(test)]
mod tests {
    use rtlola_io_plugins::inputs::{ArrayFactory, VectorFactory};
    use rtlola_io_plugins::outputs::{Change, sort_incremental};
    use rtlola_io_plugins::time::RelativeFloat;
    use rtlola_io_plugins::value::Value;
    use std::convert::Infallible;
    use std::time::{Duration, Instant};

    use crate::ConfigBuilder;
    use crate::config::OfflineMode;
    use crate::monitor::{Incremental, Monitor, RawVerdict, Total, VerdictRepresentation};

    fn setup<const N: usize, V: VerdictRepresentation + for<'a> From<RawVerdict<'a>>>(
        spec: &str,
    ) -> (
        Instant,
        Monitor<
            VectorFactory<Infallible, Vec<Value>>,
            OfflineMode<RelativeFloat>,
            V,
            RelativeFloat,
        >,
    ) {
        // Init Monitor API
        let monitor = ConfigBuilder::new()
            .spec_str(spec)
            .offline::<RelativeFloat>()
            .with_vector_events()
            .with_verdict::<V>()
            .monitor_with_data(N)
            .expect("Failed to create monitor");
        (Instant::now(), monitor)
    }

    #[test]
    fn test_const_output_literals() {
        let (start, mut monitor) = setup::<1, Total>(
            r#"
        input i_0: UInt8

        output o_0: Bool @i_0 := true
        output o_1: UInt8 @i_0 := 3
        output o_2: Int8 @i_0 := -5
        output o_3: Float32 @i_0 := -123.456
        output o_4: String @i_0 := "foobar"
        "#,
        );
        let v = Value::Unsigned(3);
        let res = monitor
            .accept_event(vec![v.clone()], start.elapsed())
            .expect("Failed to accept value");
        assert!(res.timed.is_empty());
        let res = res.event;
        assert_eq!(res.inputs[0], Some(v));
        assert_eq!(res.unparameterized_outputs[0], Some(Value::Bool(true)));
        assert_eq!(res.unparameterized_outputs[1], Some(Value::Unsigned(3)));
        assert_eq!(res.unparameterized_outputs[2], Some(Value::Signed(-5)));
        assert_eq!(
            res.unparameterized_outputs[3],
            Some(Value::try_from(-123.456).unwrap())
        );
        assert_eq!(
            res.unparameterized_outputs[4],
            Some(Value::Str("foobar".into()))
        );
    }

    #[test]
    fn test_count_window() {
        let (_, mut monitor) = setup::<1, Incremental>(
            "input a: UInt16\noutput b: UInt16 @0.25Hz := a.aggregate(over: 40s, using: count)",
        );

        let n = 25;
        let mut time = Duration::from_secs(45);
        let res = monitor
            .accept_event(vec![Value::Unsigned(1)], time)
            .expect("Failed to accept value");
        assert!(res.event.is_empty());
        assert_eq!(res.timed.len(), 11);
        assert!(res.timed.iter().all(|(time, change)| {
            time.as_secs() % 4 == 0
                && change[0].0 == monitor.ir.unparameterized_outputs[0].reference
                && change[0].1[0] == Change::Value(None, Value::Unsigned(0))
        }));
        for v in 2..=n {
            time += Duration::from_secs(1);
            let res = monitor
                .accept_event(vec![Value::Unsigned(v)], time)
                .expect("Failed to accept value");

            assert_eq!(res.event.len(), 0);
            if (v - 1) % 4 == 0 {
                assert_eq!(res.timed.len(), 1);
                assert_eq!(
                    res.timed[0].1[0].1[0],
                    Change::Value(None, Value::Unsigned(v - 1))
                );
            } else {
                assert_eq!(res.timed.len(), 0);
            }
        }
    }

    #[test]
    fn test_spawn_eventbased() {
        let (_, mut monitor) = setup::<2, Total>(
            "input a: Int32\n\
                  input b: Int32\n\
                  output c(x: Int32) spawn with a eval with x + a\n\
                  output d := b",
        );

        let res = monitor
            .accept_event(vec![Value::Signed(15), Value::None], Duration::from_secs(1))
            .expect("Failed to accept value");
        let expected = Total {
            inputs: vec![Some(Value::Signed(15)), None],
            parameterized_outputs: vec![vec![(
                Some(vec![Value::Signed(15)]),
                Some(Value::Signed(30)),
            )]],
            unparameterized_outputs: vec![None],
        };
        assert_eq!(res.event, expected);
        assert_eq!(res.timed.len(), 0);

        let res = monitor
            .accept_event(
                vec![Value::Signed(20), Value::Signed(7)],
                Duration::from_secs(2),
            )
            .expect("Failed to accept value");
        let expected = Total {
            inputs: vec![Some(Value::Signed(20)), Some(Value::Signed(7))],
            parameterized_outputs: vec![vec![
                (Some(vec![Value::Signed(15)]), Some(Value::Signed(35))),
                (Some(vec![Value::Signed(20)]), Some(Value::Signed(40))),
            ]],
            unparameterized_outputs: vec![Some(Value::Signed(7))],
        };
        assert_eq!(res.event.sort(), expected.sort());
        assert_eq!(res.timed.len(), 0);

        let res = monitor
            .accept_event(vec![Value::None, Value::Signed(42)], Duration::from_secs(3))
            .expect("Failed to accept value");
        let expected = Total {
            inputs: vec![Some(Value::Signed(20)), Some(Value::Signed(42))],
            parameterized_outputs: vec![vec![
                (Some(vec![Value::Signed(15)]), Some(Value::Signed(35))),
                (Some(vec![Value::Signed(20)]), Some(Value::Signed(40))),
            ]],
            unparameterized_outputs: vec![Some(Value::Signed(42))],
        };
        assert_eq!(res.event.sort(), expected.sort());
        assert_eq!(res.timed.len(), 0);
    }

    #[test]
    fn test_eval_close() {
        let (_, mut monitor) = setup::<1, Incremental>(
            "input a: Int32\n\
                  output c(x: Int32)\n\
                    spawn with a \n\
                    close @a when true\n\
                    eval with x + a",
        );

        let res = monitor
            .accept_event(vec![Value::Signed(15)], Duration::from_secs(1))
            .expect("Failed to accept value");
        let mut expected = vec![
            Change::Spawn(vec![Value::Signed(15)]),
            Change::Value(Some(vec![Value::Signed(15)]), Value::Signed(30)),
            Change::Close(vec![Value::Signed(15)]),
        ];
        expected.sort();
        assert!(res.timed.is_empty());
        assert_eq!(
            res.event[0].0,
            monitor.ir.parameterized_outputs[0].reference
        );

        assert_eq!(sort_incremental(res.event)[0].1, expected);
    }
}
