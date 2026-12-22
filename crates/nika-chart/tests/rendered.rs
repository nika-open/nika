// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! What a person reads on a rendered chart (#2436): the bars and their colours, the legend, the
//! labels. A chart that is wrong is worse than a refusal.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nika_chart::data::{Row, Value, row};
use nika_chart::error::ChartError;
use nika_chart::spec::{Channel, ChartSpec, ChartType, Semantic};

fn s(v: &str) -> Value {
    Value::Str(v.to_owned())
}

fn n(v: f64) -> Value {
    Value::Num(v)
}

fn spec(chart: ChartType, x: (&str, Semantic), y: (&str, Semantic)) -> ChartSpec {
    ChartSpec {
        chart,
        title: "t".to_owned(),
        x: Channel::new(x.0, x.1),
        y: Channel::new(y.0, y.1),
        y_lo: None,
        y_hi: None,
        y2: None,
        color: None,
        width: 520,
        height: 300,
    }
}

fn split_bar() -> ChartSpec {
    ChartSpec {
        color: Some(Channel::new("topic", Semantic::Category)),
        ..spec(
            ChartType::Bar,
            ("day", Semantic::Category),
            ("n", Semantic::Count),
        )
    }
}

/// The texts of an SVG, in drawing order.
fn texts(svg: &str) -> Vec<String> {
    svg.split("<text ")
        .skip(1)
        .filter_map(|t| {
            t.split_once('>')?
                .1
                .split_once("</text>")
                .map(|(t, _)| t.to_owned())
        })
        .collect()
}

/// The class and the left edge of every bar drawn.
fn bars(svg: &str) -> Vec<(String, f64)> {
    svg.split("<path d=\"M")
        .skip(1)
        .filter_map(|path| {
            let class = path.split_once("Z\" class=\"")?.1.split_once('"')?.0;
            let x = path.split_once(' ')?.0.parse().ok()?;
            Some((class.to_owned(), x))
        })
        .collect()
}

fn count(all: &[String], text: &str) -> usize {
    all.iter().filter(|t| t.as_str() == text).count()
}

#[test]
fn a_colour_split_draws_one_bar_per_series_with_a_legend() {
    let rows: Vec<Row> = [
        ("lun", "IA", 3.0),
        ("lun", "Rust", 1.0),
        ("mar", "Rust", 2.0),
    ]
    .iter()
    .map(|(day, topic, v)| row(&[("day", s(day)), ("topic", s(topic)), ("n", n(*v))]))
    .collect();
    let chart = nika_chart::compile(&split_bar(), &rows).expect("compile");
    let drawn = bars(&chart.svg);
    let classes: Vec<&str> = drawn.iter().map(|(class, _)| class.as_str()).collect();
    assert_eq!(classes, ["s0", "s1", "s1"], "one colour per series");
    let [(_, ia), (_, rust), (_, tuesday)] = drawn.as_slice() else {
        panic!("{drawn:?}");
    };
    assert!(ia < rust && rust < tuesday, "{drawn:?}");
    let read = texts(&chart.svg);
    assert_eq!(count(&read, "lun"), 1, "a category is named once: {read:?}");
    assert_eq!(
        (count(&read, "IA"), count(&read, "Rust")),
        (1, 1),
        "{read:?}"
    );
    let vega = chart.vega_lite.expect("vega");
    assert!(vega.contains("\"xOffset\":{\"field\":\"topic\"}"), "{vega}");
    assert_eq!(
        nika_chart::attest::verify_artifact(&chart.svg, &rows),
        nika_chart::attest::Verdict::Match
    );
}

/// One series per category (a status beside each page) keeps one full bar in each band.
#[test]
fn a_colour_per_category_keeps_one_bar_in_the_middle_of_its_band() {
    let rows: Vec<Row> = [("a", "ok", 3.0), ("b", "failed", 1.0)]
        .iter()
        .map(|(day, topic, v)| row(&[("day", s(day)), ("topic", s(topic)), ("n", n(*v))]))
        .collect();
    let split = nika_chart::compile(&split_bar(), &rows).expect("compile");
    let plain = ChartSpec {
        color: None,
        ..split_bar()
    };
    let plain = nika_chart::compile(&plain, &rows).expect("compile");
    let left = |svg: &str| bars(svg).into_iter().map(|(_, x)| x).collect::<Vec<_>>();
    assert_eq!(left(&split.svg), left(&plain.svg), "the bars do not move");
    let classes: Vec<String> = bars(&split.svg)
        .into_iter()
        .map(|(class, _)| class)
        .collect();
    assert_eq!(classes, ["s0", "s1"]);
    assert!(!split.vega_lite.expect("vega").contains("xOffset"));
}

/// Two rows for one bar keep a bar each, as they had, in the colour of their series: adding
/// them, or drawing one over the other, would show a value nobody gave.
#[test]
fn two_values_for_one_series_and_category_are_two_bars() {
    let rows: Vec<Row> = [("lun", "IA", 3.0), ("mar", "Rust", 1.0), ("lun", "IA", 2.0)]
        .iter()
        .map(|(day, topic, v)| row(&[("day", s(day)), ("topic", s(topic)), ("n", n(*v))]))
        .collect();
    let chart = nika_chart::compile(&split_bar(), &rows).expect("compile");
    let drawn = bars(&chart.svg);
    let classes: Vec<&str> = drawn.iter().map(|(class, _)| class.as_str()).collect();
    assert_eq!(classes, ["s0", "s1", "s0"]);
    assert!(
        drawn.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "side by side, in the order given: {drawn:?}"
    );
    let read = texts(&chart.svg);
    assert_eq!((count(&read, "lun"), count(&read, "mar")), (2, 1));
}

/// A row that lacks the field is a series of its own; a field no row holds is a mistake.
#[test]
fn rows_without_the_colour_field_are_a_series() {
    let mut rows = vec![
        row(&[("day", s("lun")), ("topic", s("IA")), ("n", n(3.0))]),
        row(&[("day", s("mar")), ("n", n(1.0))]),
    ];
    let chart = nika_chart::compile(&split_bar(), &rows).expect("compile");
    assert_eq!(count(&texts(&chart.svg), "(none)"), 1);
    rows.remove(0);
    let refused = nika_chart::compile(&split_bar(), &rows).expect_err("no such field");
    assert!(
        matches!(&refused, ChartError::UnknownField { field } if field == "topic"),
        "{refused:?}"
    );
}

/// Past the seven colours of the palette they come round again: the receipt says so, whether the
/// series are named by a text or by a number.
#[test]
fn series_that_share_a_colour_are_announced() {
    let rows: Vec<Row> = (2017..2025)
        .map(|year| {
            row(&[
                ("day", s("lun")),
                ("topic", n(f64::from(year))),
                ("n", n(1.0)),
            ])
        })
        .collect();
    let chart = nika_chart::compile(&split_bar(), &rows).expect("compile");
    let drawn = bars(&chart.svg);
    assert_eq!(drawn.len(), 8);
    assert_eq!(drawn[0].0, drawn[7].0, "the eighth takes the first colour");
    let said = chart.warnings.join(" ");
    assert!(said.contains("8 series exceed the 7-hue"), "{said}");
}

#[test]
fn a_day_with_nothing_to_report_is_a_flat_chart() {
    let zeros: Vec<Row> = ["lun", "mar"]
        .iter()
        .map(|day| row(&[("day", s(day)), ("n", n(0.0))]))
        .collect();
    let bar = spec(
        ChartType::Bar,
        ("day", Semantic::Category),
        ("n", Semantic::Count),
    );
    let chart = nika_chart::compile(&bar, &zeros).expect("all zero");
    let read = texts(&chart.svg);
    assert!(count(&read, "0") >= 3 && count(&read, "1") == 1, "{read:?}");

    // A line of equal values, one of zeros, and a single point.
    let line = |values: &[f64]| -> Vec<Row> {
        (values.iter().enumerate())
            .map(|(i, v)| {
                row(&[
                    ("x", n(f64::from(u32::try_from(i).expect("small")))),
                    ("n", n(*v)),
                ])
            })
            .collect()
    };
    for kind in [ChartType::Line, ChartType::Scatter] {
        let spec = spec(kind, ("x", Semantic::Count), ("n", Semantic::Count));
        for values in [&[5.0, 5.0, 5.0][..], &[0.0, 0.0], &[-2.0, -2.0], &[7.0]] {
            let chart = nika_chart::compile(&spec, &line(values));
            let chart = chart.unwrap_or_else(|e| panic!("{kind:?} {values:?}: {e}"));
            assert!(
                chart.svg.contains("<circle") || chart.svg.contains("<path"),
                "{kind:?}"
            );
        }
    }
    let equal = nika_chart::compile(
        &spec(
            ChartType::Line,
            ("x", Semantic::Count),
            ("n", Semantic::Usd),
        ),
        &line(&[5.0, 5.0]),
    )
    .expect("equal");
    assert!(
        texts(&equal.svg).iter().any(|t| t == "$5"),
        "{:?}",
        texts(&equal.svg)
    );
}

#[test]
fn small_values_keep_enough_digits_on_the_bars_and_the_axis() {
    let rows: Vec<Row> = [("a", 0.004), ("b", 0.012)]
        .iter()
        .map(|(name, v)| row(&[("name", s(name)), ("rate", n(*v))]))
        .collect();
    let bar = spec(
        ChartType::Bar,
        ("name", Semantic::Category),
        ("rate", Semantic::Count),
    );
    let chart = nika_chart::compile(&bar, &rows).expect("compile");
    let read = texts(&chart.svg);
    assert!(read.iter().any(|t| t == "0.012"), "{read:?}");
    assert!(read.iter().any(|t| t == "0.004"), "{read:?}");
    assert_eq!(count(&read, "0"), 1, "only the origin reads zero: {read:?}");
}

#[test]
fn dates_as_text_and_epoch_seconds_are_refused_with_the_way_to_give_them() {
    let line = spec(
        ChartType::Line,
        ("day", Semantic::Timestamp),
        ("n", Semantic::Count),
    );
    let refusal = |first: Value, second: Value| {
        let rows = [
            row(&[("day", first), ("n", n(12.0))]),
            row(&[("day", second), ("n", n(15.0))]),
        ];
        nika_chart::compile(&line, &rows)
    };
    let text = refusal(s("2026-01-05"), s("2026-01-06")).expect_err("text");
    assert!(
        matches!(&text, ChartError::NotEpochMillis { row: 0, .. }),
        "{text:?}"
    );
    assert_eq!(text.code(), "006");
    let said = text.to_string();
    assert!(
        said.contains("epoch milliseconds") && said.contains("`2026-01-05`"),
        "{said}"
    );
    assert!(
        said.contains("(.day + \"T00:00:00Z\" | fromdate * 1000)"),
        "{said}"
    );
    let said = refusal(s("2026-01-05T10:00:00Z"), s("2026-01-06T10:00:00Z"))
        .expect_err("text")
        .to_string();
    assert!(said.contains("(.day | fromdate * 1000)"), "{said}");
    let said = refusal(s("2026"), s("2027")).expect_err("text").to_string();
    assert!(
        said.contains("`2026`: give the moment") && !said.contains("fromdate"),
        "{said}"
    );
    let said = refusal(n(1_765_900_800.0), n(1_765_987_200.0))
        .expect_err("seconds")
        .to_string();
    assert!(
        said.contains("1970-01-21 read as milliseconds")
            && said.contains("2025-12-16 read as seconds")
            && said.contains("multiply by 1000"),
        "{said}"
    );
    let chart = refusal(n(1_765_900_800_000.0), n(1_765_987_200_000.0)).expect("milliseconds");
    assert!(
        texts(&chart.svg).iter().any(|t| t.starts_with("12-16")),
        "{:?}",
        texts(&chart.svg)
    );
    // A column that starts at the epoch is milliseconds, small as its first values are.
    assert!(refusal(n(0.0), n(1_765_987_200_000.0)).is_ok());
}

#[test]
fn many_categories_read_and_the_receipt_says_what_was_left_out() {
    let rows: Vec<Row> = (0..200)
        .map(|i| row(&[("page", s(&format!("page-{i:03}"))), ("n", n(f64::from(i)))]))
        .collect();
    let bar = spec(
        ChartType::Bar,
        ("page", Semantic::Category),
        ("n", Semantic::Count),
    );
    let chart = nika_chart::compile(&bar, &rows).expect("compile");
    let read = texts(&chart.svg);
    let names: Vec<&String> = read.iter().filter(|t| t.starts_with("page-")).collect();
    assert!((2..30).contains(&names.len()), "{names:?}");
    assert!(
        !read.iter().any(|t| t == "\u{2026}"),
        "a name cut to nothing names nothing"
    );
    let said = chart.warnings.join(" ");
    assert!(
        said.contains("200 categories") && said.contains("`width:`"),
        "{said}"
    );
}
