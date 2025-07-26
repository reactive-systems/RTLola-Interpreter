use rtlola_frontend::mir::Expression;

use crate::{
    Value,
    closuregen::{CompiledExpr, Expr},
};

fn compute_length(val: Value) -> Value {
    let Value::Tuple(vec) = val else {
        panic!("Expected vector");
    };
    let sum_squares = vec
        .into_iter()
        .map(|x| x.clone() * x)
        .reduce(|acc, x| acc + x)
        .unwrap();
    let Value::Float(f) = sum_squares else {
        unreachable!()
    };
    Value::Float(f.sqrt().try_into().unwrap())
}

fn map(val: Value, f: impl Fn(Value) -> Value + 'static) -> Value {
    let Value::Tuple(val) = val else {
        unreachable!()
    };
    Value::Tuple(val.into_iter().map(f).collect())
}

pub fn vec_constructor(args: Vec<Expression>) -> CompiledExpr {
    let args: Vec<_> = args.into_iter().map(Expression::compile).collect();
    CompiledExpr::new(move |ctx| Value::Tuple(args.iter().map(|e| e.execute(ctx)).collect()))
}

pub fn unwrap(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 1);
    args.into_iter().next().unwrap().compile()
}

fn elementwise_op(
    args: Vec<Expression>,
    f: impl Fn(Value, Value) -> Value + 'static,
) -> CompiledExpr {
    assert_eq!(args.len(), 2);
    let args: Vec<_> = args.into_iter().map(Expression::compile).collect();
    CompiledExpr::new(move |ctx| {
        let lhs = args[0].execute(ctx);
        let rhs = args[1].execute(ctx);
        let (Value::Tuple(lhs), Value::Tuple(rhs)) = (lhs, rhs) else {
            panic!("checked by type checker")
        };
        Value::Tuple(
            lhs.into_iter()
                .zip(rhs)
                .map(|(lhs, rhs)| f(lhs, rhs))
                .collect(),
        )
    })
}

pub fn elementwise_add(args: Vec<Expression>) -> CompiledExpr {
    elementwise_op(args, |lhs, rhs| lhs + rhs)
}

pub fn elementwise_sub(args: Vec<Expression>) -> CompiledExpr {
    elementwise_op(args, |lhs, rhs| lhs - rhs)
}

pub fn elementwise_mul(args: Vec<Expression>) -> CompiledExpr {
    elementwise_op(args, |lhs, rhs| lhs * rhs)
}

pub fn elementwise_div(args: Vec<Expression>) -> CompiledExpr {
    elementwise_op(args, |lhs, rhs| lhs / rhs)
}

pub fn dot_product(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 2);
    let args: Vec<_> = args.into_iter().map(Expression::compile).collect();
    CompiledExpr::new(move |ctx| {
        let lhs = args[0].execute(ctx);
        let rhs = args[1].execute(ctx);
        let (Value::Tuple(lhs), Value::Tuple(rhs)) = (lhs, rhs) else {
            panic!("checked by type checker")
        };
        lhs.into_iter()
            .zip(rhs)
            .map(|(l, r)| l * r)
            .reduce(|acc, x| acc + x)
            .unwrap()
    })
}

pub fn cross_product(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 2);
    let args: Vec<_> = args.into_iter().map(Expression::compile).collect();
    CompiledExpr::new(move |ctx| {
        let lhs = match args[0].execute(ctx) {
            Value::Tuple(v) if v.len() == 3 => v,
            _ => panic!("Expected 3D vector"),
        };
        let rhs = match args[1].execute(ctx) {
            Value::Tuple(v) if v.len() == 3 => v,
            _ => panic!("Expected 3D vector"),
        };
        let [a1, a2, a3]: [Value; 3] = lhs.into_vec().try_into().unwrap();
        let [b1, b2, b3]: [Value; 3] = rhs.into_vec().try_into().unwrap();
        Value::Tuple(
            [
                a2.clone() * b3.clone() - a3.clone() * b2.clone(),
                a3 * b1.clone() - a1.clone() * b3,
                a1 * b2 - a2 * b1,
            ]
            .into_iter()
            .collect(),
        )
    })
}

pub fn length(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 1);
    let arg = args.into_iter().next().unwrap().compile();
    CompiledExpr::new(move |ctx| {
        let val = arg.execute(ctx);
        compute_length(val)
    })
}

pub fn normalize(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 1);
    let arg = args.into_iter().next().unwrap().compile();
    CompiledExpr::new(move |ctx| {
        let val = arg.execute(ctx);
        let len = compute_length(val.clone());
        map(val, move |val| val / len.clone())
    })
}

pub fn scalar_mul(args: Vec<Expression>) -> CompiledExpr {
    assert_eq!(args.len(), 2);
    let arg: Vec<_> = args.into_iter().map(|exp| exp.compile()).collect();
    CompiledExpr::new(move |ctx| {
        let val = arg[0].execute(ctx);
        let scalar = arg[1].execute(ctx);
        map(val, move |val| val / scalar.clone())
    })
}
