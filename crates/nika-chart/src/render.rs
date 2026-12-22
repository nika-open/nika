// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Renderers · v0 slice = bar, line, `area_band` (scatter/heatmap = W1.2).
//! Encoding honesty law: PREDICTIONS are dashed · OBSERVATIONS are solid.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)] // plot-space mapping casts (deliberate)
use std::collections::{BTreeMap, BTreeSet};

use crate::band_labels;
use crate::data::{self, Row, Value};
use crate::error::ChartError;
use crate::fmt;
use crate::layout::{self, Frame, LABEL_PX, TITLE_PX};
use crate::metrics;
use crate::palette;
use crate::scale::{Band, Linear};
use crate::spec::{ChartSpec, ChartType, Semantic};
use crate::svg::{Anchor, Svg};
use crate::ticks::{TickSpec, extended_wilkinson, extended_wilkinson_opts};

/// Y domain policy. Bars ALWAYS anchor zero (length encoding · Cleveland-
/// `McGill`). Lines/bands encode position: anchor zero only when the data
/// already lives near it (lo < 0.4·hi) · else zoom with 8% padding.
fn y_domain(series: &[&[f64]], field: &str, anchor_zero: bool) -> Result<(f64, f64), ChartError> {
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for s in series {
        if let Some((a, b)) = data::extent(s) {
            lo = lo.min(a);
            hi = hi.max(b);
        }
    }
    if lo > hi {
        return Err(ChartError::EmptyData);
    }
    let anchored = anchor_zero || lo < 0.0 || (hi > 0.0 && lo < 0.4 * hi);
    let (lo, hi) = if anchored {
        (
            if lo < 0.0 { lo * 1.05 } else { 0.0 },
            if hi > 0.0 { hi * 1.05 } else { 0.0 },
        )
    } else if is_flat(lo, hi) {
        around(lo)
    } else {
        let pad = (hi - lo) * 0.08;
        (lo - pad, hi + pad)
    };
    // Every value is zero: a flat chart on an axis that reads, never a failed run (#2436).
    let hi = if lo == 0.0 && hi == 0.0 { 1.0 } else { hi };
    if hi - lo <= 0.0 {
        return Err(ChartError::DomainCollapsed {
            field: field.to_owned(),
        });
    }
    Ok((lo, hi))
}

/// Whether a column holds one value, as a series with nothing to report does: the difference, if
/// any, is below what an f64 of that size says.
fn is_flat(lo: f64, hi: f64) -> bool {
    hi - lo <= lo.abs().max(hi.abs()) * 1e-12
}

/// The domain a single value is drawn in: a tenth of itself on each side, so the line is flat
/// and its axis still reads; one from zero to one when it is zero.
fn around(value: f64) -> (f64, f64) {
    if value == 0.0 {
        return (0.0, 1.0);
    }
    let half = value.abs() * 0.1;
    (value - half, value + half)
}

/// The x domain of a quantity, opened when every row stands at one x: a day on each side of a
/// date, one on each side of a count.
fn x_domain(values: &[f64], sem: Semantic) -> Result<(f64, f64), ChartError> {
    let (lo, hi) = data::extent(values).ok_or(ChartError::EmptyData)?;
    if !is_flat(lo, hi) {
        return Ok((lo, hi));
    }
    Ok(match sem {
        Semantic::Timestamp => (lo - 86_400_000.0, lo + 86_400_000.0),
        Semantic::Count => (lo.floor() - 1.0, lo.ceil() + 1.0),
        _ => around(lo),
    })
}

fn y_ticks(
    lo: f64,
    hi: f64,
    sem: Semantic,
    field: &str,
) -> Result<(TickSpec, Vec<String>), ChartError> {
    let t = extended_wilkinson(lo, hi, 5.0).ok_or(ChartError::DomainCollapsed {
        field: field.to_owned(),
    })?;
    Ok((t, tick_labels(&t, sem)))
}

/// The label of each tick, with the detail that tells it from its neighbours and holds it to its
/// value (a tick at 0.25 reads `0.25`, never `0.3`).
fn tick_labels(t: &TickSpec, sem: Semantic) -> Vec<String> {
    let values = t.values();
    let more = fmt::detail(&values, sem, t.lstep.abs() * 0.01, true);
    values
        .iter()
        .map(|v| fmt::label_with(*v, sem, more))
        .collect()
}

/// Background + title + the visible data fingerprint (bottom-right · the
/// receipt ON the chart · philosophy law 5). `data8` = `data_sha256` prefix.
fn chrome(svg: &mut Svg, frame: &Frame, title: &str, data8: &str) {
    svg.rect(
        0.0,
        0.0,
        f64::from(frame.canvas_w),
        f64::from(frame.canvas_h),
        palette::BG,
        None,
    );
    svg.text(
        frame.x0,
        14.0 + TITLE_PX * 0.5,
        title,
        TITLE_PX,
        palette::INK,
        Anchor::Start,
        Some(600),
    );
    svg.text(
        f64::from(frame.canvas_w) - 6.0,
        f64::from(frame.canvas_h) - 5.0,
        &format!("nika \u{b7} data {data8}"),
        8.0,
        palette::INK_SOFT,
        Anchor::End,
        None,
    );
}

/// Horizontal gridlines + y tick labels + left axis line.
fn y_grid(svg: &mut Svg, frame: &Frame, t: &TickSpec, labels: &[String], ys: &Linear) {
    let segs: Vec<(f64, f64, f64)> = t
        .values()
        .iter()
        .map(|v| (frame.x0, frame.x0 + frame.pw, ys.map(*v)))
        .collect();
    svg.h_segments(&segs, palette::GRID, 1.0);
    for (v, label) in t.values().iter().zip(labels) {
        svg.text(
            frame.x0 - 8.0,
            ys.map(*v) + LABEL_PX * 0.34,
            label,
            LABEL_PX,
            palette::INK_SOFT,
            Anchor::End,
            None,
        );
    }
    svg.v_segments(
        &[(frame.x0, frame.y0, frame.y0 + frame.ph)],
        palette::AXIS,
        1.0,
    );
    svg.h_segments(
        &[(frame.x0, frame.x0 + frame.pw, frame.y0 + frame.ph)],
        palette::AXIS,
        1.0,
    );
}

/// Linear x ticks under the plot.
fn x_axis_linear(svg: &mut Svg, frame: &Frame, t: &TickSpec, sem: Semantic, xs: &Linear) {
    let mut ticks: Vec<(f64, f64, f64)> = Vec::new();
    for (v, label) in t.values().into_iter().zip(tick_labels(t, sem)) {
        let x = xs.map(v);
        if x < frame.x0 - 0.5 || x > frame.x0 + frame.pw + 0.5 {
            continue;
        }
        ticks.push((x, frame.y0 + frame.ph, frame.y0 + frame.ph + 4.0));
        svg.text(
            x,
            frame.y0 + frame.ph + 6.0 + LABEL_PX,
            &label,
            LABEL_PX,
            palette::INK_SOFT,
            Anchor::Middle,
            None,
        );
    }
    svg.v_segments(&ticks, palette::AXIS, 1.0);
}

/// The bars of a chart: the band each row stands in, and with a `color:` field the series it
/// belongs to (one colour each, named in the legend).
struct Bars {
    /// The name under each band.
    cats: Vec<String>,
    series: Vec<String>,
    /// The band and the series of each row.
    at: Vec<(usize, usize)>,
    /// Whether a band holds several bars, one beside the other.
    grouped: bool,
}

impl Bars {
    fn of(spec: &ChartSpec, rows: &[Row]) -> Result<Self, ChartError> {
        let names = data::string_column(rows, &spec.x.field)?;
        let split = match &spec.color {
            Some(color) => series_column(rows, &color.field)?,
            None => Vec::new(),
        };
        let (cats, series) = (uniq_ordered(&names), uniq_ordered(&split));
        let (cat_at, series_at) = (places(&cats), places(&series));
        let at: Vec<(usize, usize)> = (names.iter().zip(&split))
            .map(|(cat, one)| {
                let place = |all: &BTreeMap<&str, usize>, name: &str| {
                    all.get(name).copied().unwrap_or_default()
                };
                (place(&cat_at, cat), place(&series_at, one))
            })
            .collect();
        let distinct = at.iter().collect::<BTreeSet<_>>().len();
        // One band per category holds its bars side by side. With no series, or with two rows
        // for one bar, each row keeps a band of its own: every value given is drawn.
        if spec.color.is_none() || distinct < at.len() {
            let series_of = |row: usize| at.get(row).map_or(0, |(_, series)| *series);
            return Ok(Self {
                at: (0..names.len()).map(|row| (row, series_of(row))).collect(),
                cats: names,
                series,
                grouped: false,
            });
        }
        Ok(Self {
            grouped: at.len() > cats.len(),
            cats,
            series,
            at,
        })
    }

    /// Where the bar of `row` stands in its band: its left edge, its width, and the width its
    /// label may take. A bar never fills its slot — cap the mark and let the band's leftover be
    /// air (thick saturated blocks read loud). 48 viewBox units = 24 displayed px on the 2× grid.
    fn place(&self, band: &Band, row: usize) -> (f64, f64, f64, usize) {
        let (cat, series) = self.at.get(row).copied().unwrap_or_default();
        let (sx, sw) = band.slot(cat);
        if !self.grouped {
            let w = sw.min(48.0);
            return (sx + (sw - w) / 2.0, w, band.step_width(), series);
        }
        // One slot per series in every category, so a colour keeps its place from one to the next.
        let slot = (sw / self.series.len().max(1) as f64).min(52.0);
        let left = sx + (sw - slot * self.series.len() as f64) / 2.0 + slot * series as f64;
        let w = (slot * 0.92).min(48.0);
        (left + (slot - w) / 2.0, w, slot, series)
    }
}

/// The place of each name in `names`.
fn places(names: &[String]) -> BTreeMap<&str, usize> {
    (names.iter().enumerate())
        .map(|(place, name)| (name.as_str(), place))
        .collect()
}

/// Whether the bars of `rows` stand several to a category (the Vega-Lite twin offsets them too,
/// where its own default would stack them).
pub(crate) fn bars_are_grouped(spec: &ChartSpec, rows: &[Row]) -> bool {
    Bars::of(spec, rows).is_ok_and(|bars| bars.grouped)
}

/// The field that splits a chart into series, as the names of the legend: a number (a year, a
/// level) names a series too, and the rows that lack the field are one of their own.
pub(crate) fn series_column(rows: &[Row], field: &str) -> Result<Vec<String>, ChartError> {
    if !rows.iter().any(|row| row.contains_key(field)) {
        return Err(ChartError::UnknownField {
            field: field.to_owned(),
        });
    }
    Ok((rows.iter())
        .map(|row| match row.get(field) {
            Some(Value::Str(name)) => name.clone(),
            Some(Value::Num(value)) => fmt::fixed_trim(*value, 9),
            None => "(none)".to_owned(),
        })
        .collect())
}

/// Bar chart · categories × quantity (per-node duration), one bar per series when `color:` splits
/// them.
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn bar(
    spec: &ChartSpec,
    rows: &[Row],
    manifest: &str,
    data8: &str,
) -> Result<String, ChartError> {
    let bars = Bars::of(spec, rows)?;
    let vals = data::numeric_column(rows, &spec.y.field)?;
    let (lo, hi) = y_domain(&[&vals], &spec.y.field, true)?;
    let (t, labels) = y_ticks(lo, hi, spec.y.semantic, &spec.y.field)?;
    let frame = layout::frame(spec.width, spec.height, &labels, spec.color.is_some());
    let ys = Linear::new(t.lmin, t.lmax(), frame.y0 + frame.ph, frame.y0);
    let band = Band::new(bars.cats.len(), frame.x0, frame.x0 + frame.pw);

    let mut svg = Svg::open(spec.width, spec.height, &spec.title, Some(manifest));
    chrome(&mut svg, &frame, &spec.title, data8);
    y_grid(&mut svg, &frame, &t, &labels, &ys);

    let zero_y = ys.map(0.0);
    let more = fmt::detail(&vals, spec.y.semantic, (t.lmax() - t.lmin) * 0.01, false);
    for (i, v) in vals.iter().enumerate() {
        let (x, w, room, series) = bars.place(&band, i);
        let yv = ys.map(*v);
        let (top, h, up) = if yv <= zero_y {
            (yv, zero_y - yv, true)
        } else {
            (zero_y, yv - zero_y, false)
        };
        svg.bar(x, top, w, h.max(0.0), palette::categorical(series), up);
        // Value label above the bar when it fits.
        let vl = fmt::label_with(*v, spec.y.semantic, more);
        if metrics::measure(&vl, 10.0) <= room {
            svg.text(
                x + w / 2.0,
                top - 4.0,
                &vl,
                10.0,
                palette::INK_SOFT,
                Anchor::Middle,
                None,
            );
        }
    }
    category_labels(&mut svg, &frame, &bars.cats, &band);
    let entries: Vec<(Glyph, &str)> = (bars.series.iter().enumerate())
        .map(|(i, name)| (Glyph::Swatch(palette::categorical(i)), name.as_str()))
        .collect();
    legend(&mut svg, &frame, &entries);
    Ok(svg.close())
}

/// The names of the categories under their bands, those that fit ([`band_labels::fit`]).
fn category_labels(svg: &mut Svg, frame: &Frame, cats: &[String], band: &Band) {
    for (i, label) in band_labels::fit(cats, band.step_width()).drawn {
        svg.text(
            band.center(i),
            frame.y0 + frame.ph + 6.0 + LABEL_PX,
            &label,
            LABEL_PX,
            palette::INK_SOFT,
            Anchor::Middle,
            None,
        );
    }
}

/// What a person is told when some names of the categories are not drawn.
pub(crate) fn labels_note(spec: &ChartSpec, rows: &[Row]) -> Option<String> {
    let (cats, frame) = match spec.chart {
        ChartType::Bar => {
            let bars = Bars::of(spec, rows).ok()?;
            let vals = data::numeric_column(rows, &spec.y.field).ok()?;
            let (lo, hi) = y_domain(&[&vals], &spec.y.field, true).ok()?;
            let (_, labels) = y_ticks(lo, hi, spec.y.semantic, &spec.y.field).ok()?;
            let frame = layout::frame(spec.width, spec.height, &labels, spec.color.is_some());
            (bars.cats, frame)
        }
        ChartType::Heatmap => {
            let xcats = uniq_ordered(&data::string_column(rows, &spec.x.field).ok()?);
            let ycats = uniq_ordered(&data::string_column(rows, &spec.y.field).ok()?);
            let labels = row_labels(&ycats, spec.width);
            (xcats, layout::frame(spec.width, spec.height, &labels, true))
        }
        _ => return None,
    };
    let band = Band::new(cats.len(), frame.x0, frame.x0 + frame.pw);
    let labels = band_labels::fit(&cats, band.step_width());
    band_labels::note(cats.len(), &labels, frame.pw)
}

/// The names of a heatmap's rows, in at most four tenths of the canvas: a long one is cut in its
/// middle, where the plot it names would have no width left.
fn row_labels(ycats: &[String], width: u32) -> Vec<String> {
    let room = f64::from(width) * 0.4;
    (ycats.iter())
        .map(|name| metrics::truncate_middle(name, LABEL_PX, room))
        .collect()
}

/// Line chart · ordered quantity (run-over-run cost) + point markers.
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn line(
    spec: &ChartSpec,
    rows: &[Row],
    manifest: &str,
    data8: &str,
) -> Result<String, ChartError> {
    let xv = data::numeric_column(rows, &spec.x.field)?;
    let yv = data::numeric_column(rows, &spec.y.field)?;
    let (xlo, xhi) = x_domain(&xv, spec.x.semantic)?;
    let xt = extended_wilkinson_opts(xlo, xhi, 6.0, spec.x.semantic == Semantic::Count).ok_or(
        ChartError::DomainCollapsed {
            field: spec.x.field.clone(),
        },
    )?;
    // Optional series split (color channel · one line per category ·
    // first-appearance order · Okabe-Ito cycle).
    let series: Option<SeriesSplit> = match &spec.color {
        Some(ch) => {
            let cats = data::string_column(rows, &ch.field)?;
            let names = uniq_ordered(&cats);
            let groups = names
                .iter()
                .map(|name| {
                    let mut sx = Vec::new();
                    let mut sy = Vec::new();
                    for ((x, y), c) in xv.iter().zip(&yv).zip(&cats) {
                        if c == name {
                            sx.push(*x);
                            sy.push(*y);
                        }
                    }
                    (sx, sy)
                })
                .collect();
            Some((names, groups))
        }
        None => None,
    };

    let (lo, hi) = y_domain(&[&yv], &spec.y.field, false)?;
    let (t, labels) = y_ticks(lo, hi, spec.y.semantic, &spec.y.field)?;
    let frame = layout::frame(spec.width, spec.height, &labels, series.is_some());
    let ys = Linear::new(t.lmin, t.lmax(), frame.y0 + frame.ph, frame.y0);
    let xs = Linear::new(xt.lmin, xt.lmax(), frame.x0, frame.x0 + frame.pw);

    let mut svg = Svg::open(spec.width, spec.height, &spec.title, Some(manifest));
    chrome(&mut svg, &frame, &spec.title, data8);
    y_grid(&mut svg, &frame, &t, &labels, &ys);
    x_axis_linear(&mut svg, &frame, &xt, spec.x.semantic, &xs);

    // Above ~2 points/px the polyline is overdrawn noise: LTTB to the pixel
    // budget (deterministic · Steinarsson 2013 · keeps extremes) · markers
    // only when sparse enough to read individually.
    let budget = (frame.pw as usize).max(64) * 2;
    let draw_series = |svg: &mut Svg, sxv: &[f64], syv: &[f64], color: &'static str| {
        let raw: Vec<(f64, f64)> = sxv
            .iter()
            .zip(syv)
            .map(|(x, y)| (xs.map(*x), ys.map(*y)))
            .collect();
        let pts = crate::decimate::lttb(&raw, budget);
        svg.polyline(&pts, color, 1.8, None);
        if pts.len() <= 160 {
            for (x, y) in &pts {
                svg.dot(*x, *y, 2.4, color, None);
            }
        }
    };
    match &series {
        Some((names, groups)) => {
            for (i, (sxv, syv)) in groups.iter().enumerate() {
                draw_series(&mut svg, sxv, syv, palette::categorical(i));
            }
            let entries: Vec<(Glyph, &str)> = names
                .iter()
                .enumerate()
                .map(|(i, n)| (Glyph::SolidLine(palette::categorical(i)), n.as_str()))
                .collect();
            legend(&mut svg, &frame, &entries);
        }
        None => draw_series(&mut svg, &xv, &yv, palette::categorical(0)),
    }
    Ok(svg.close())
}

/// Per-series split: names (first-appearance order) + (x, y) column pairs.
type SeriesSplit = (Vec<String>, Vec<(Vec<f64>, Vec<f64>)>);

/// Legend entry glyph kinds.
enum Glyph {
    Swatch(&'static str),
    BandSwatch(&'static str),
    DashLine(&'static str),
    SolidLine(&'static str),
}

fn legend(svg: &mut Svg, frame: &Frame, entries: &[(Glyph, &str)]) {
    let y = frame.y0 - 10.0;
    let mut x = frame.x0;
    for (i, (glyph, label)) in entries.iter().enumerate() {
        // Past the plot an entry is drawn where nobody sees it: say how many are left instead.
        let left = entries.len() - i;
        let more = format!("+{left}");
        let reserved = if left > 1 {
            metrics::measure("+99", 10.0)
        } else {
            0.0
        };
        let end = x + 20.0 + metrics::measure(label, 10.0) + reserved;
        if i > 0 && end > frame.x0 + frame.pw {
            svg.text(
                x,
                y + 1.0,
                &more,
                10.0,
                palette::INK_SOFT,
                Anchor::Start,
                None,
            );
            break;
        }
        match glyph {
            Glyph::Swatch(color) => svg.rect(x, y - 7.0, 9.0, 9.0, color, None),
            Glyph::BandSwatch(color) => svg.rect(x, y - 7.0, 16.0, 9.0, color, Some(0.22)),
            Glyph::DashLine(color) => svg.polyline(
                &[(x, y - 2.5), (x + 16.0, y - 2.5)],
                color,
                1.8,
                Some((4, 3)),
            ),
            Glyph::SolidLine(color) => {
                svg.polyline(&[(x, y - 2.5), (x + 16.0, y - 2.5)], color, 1.8, None);
            }
        }
        x += 20.0;
        svg.text(
            x,
            y + 1.0,
            label,
            10.0,
            palette::INK_SOFT,
            Anchor::Start,
            None,
        );
        x += metrics::measure(label, 10.0) + 16.0;
    }
}

/// Forecast band · `y_lo..y_hi` band + dashed forecast line (y) + optional
/// solid actual overlay (y2). Predictions dashed · observations solid.
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn area_band(
    spec: &ChartSpec,
    rows: &[Row],
    manifest: &str,
    data8: &str,
) -> Result<String, ChartError> {
    let (Some(lo_ch), Some(hi_ch)) = (&spec.y_lo, &spec.y_hi) else {
        return Err(ChartError::InvalidSpec {
            reason: "area_band requires y_lo and y_hi".to_owned(),
        });
    };
    let xv = data::numeric_column(rows, &spec.x.field)?;
    let lows = data::numeric_column(rows, &lo_ch.field)?;
    let highs = data::numeric_column(rows, &hi_ch.field)?;
    let mids = data::numeric_column(rows, &spec.y.field)?;
    let actual = match &spec.y2 {
        Some(ch) => Some(data::numeric_column(rows, &ch.field)?),
        None => None,
    };

    let (xlo, xhi) = x_domain(&xv, spec.x.semantic)?;
    let xt = extended_wilkinson_opts(xlo, xhi, 6.0, spec.x.semantic == Semantic::Count).ok_or(
        ChartError::DomainCollapsed {
            field: spec.x.field.clone(),
        },
    )?;
    let mut series: Vec<&[f64]> = vec![&lows, &highs, &mids];
    if let Some(a) = &actual {
        series.push(a);
    }
    let (lo, hi) = y_domain(&series, &spec.y.field, false)?;
    let (t, labels) = y_ticks(lo, hi, spec.y.semantic, &spec.y.field)?;
    let frame = layout::frame(spec.width, spec.height, &labels, true);
    let ys = Linear::new(t.lmin, t.lmax(), frame.y0 + frame.ph, frame.y0);
    let xs = Linear::new(xt.lmin, xt.lmax(), frame.x0, frame.x0 + frame.pw);

    let mut svg = Svg::open(spec.width, spec.height, &spec.title, Some(manifest));
    chrome(&mut svg, &frame, &spec.title, data8);
    y_grid(&mut svg, &frame, &t, &labels, &ys);
    x_axis_linear(&mut svg, &frame, &xt, spec.x.semantic, &xs);

    // Band polygon: upper polyline forward + lower reversed + Z.
    let blue = palette::categorical(0);
    let up: Vec<(f64, f64)> = xv
        .iter()
        .zip(&highs)
        .map(|(x, y)| (xs.map(*x), ys.map(*y)))
        .collect();
    let lo_pts: Vec<(f64, f64)> = xv
        .iter()
        .zip(&lows)
        .map(|(x, y)| (xs.map(*x), ys.map(*y)))
        .collect();
    svg.band_path(&up, &lo_pts, blue, 0.18);

    let mid_pts: Vec<(f64, f64)> = xv
        .iter()
        .zip(&mids)
        .map(|(x, y)| (xs.map(*x), ys.map(*y)))
        .collect();
    svg.polyline(&mid_pts, blue, 1.8, Some((4, 3)));
    if let Some(av) = &actual {
        let a_pts: Vec<(f64, f64)> = xv
            .iter()
            .zip(av)
            .map(|(x, y)| (xs.map(*x), ys.map(*y)))
            .collect();
        svg.polyline(&a_pts, "#D55E00", 1.8, None);
        for (x, y) in &a_pts {
            svg.dot(*x, *y, 2.2, "#D55E00", None);
        }
    }

    let lo_name = lo_ch.field.as_str();
    let hi_name = hi_ch.field.as_str();
    let band_label = format!("{lo_name}\u{2013}{hi_name}");
    let mut entries: Vec<(Glyph, &str)> = vec![
        (Glyph::BandSwatch(blue), band_label.as_str()),
        (Glyph::DashLine(blue), "forecast"),
    ];
    if actual.is_some() {
        entries.push((Glyph::SolidLine("#D55E00"), "actual"));
    }
    legend(&mut svg, &frame, &entries);
    Ok(svg.close())
}

/// Ordered-unique categories (first-appearance order · deterministic).
pub(crate) fn uniq_ordered(vals: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for v in vals {
        if seen.insert(v.clone()) {
            out.push(v.clone());
        }
    }
    out
}

/// Scatter · two quantities (cost vs duration outliers) · exact-duplicate
/// dedupe on the 0.01px grid (stable first-wins) + translucent dots.
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn scatter(
    spec: &ChartSpec,
    rows: &[Row],
    manifest: &str,
    data8: &str,
) -> Result<String, ChartError> {
    let xv = data::numeric_column(rows, &spec.x.field)?;
    let yv = data::numeric_column(rows, &spec.y.field)?;
    let (xlo, xhi) = x_domain(&xv, spec.x.semantic)?;
    let xpad = ((xhi - xlo) * 0.06).max(f64::MIN_POSITIVE);
    // Padding never invents a sign the data does not have.
    let padded_lo = if xlo >= 0.0 {
        (xlo - xpad).max(0.0)
    } else {
        xlo - xpad
    };
    let whole = spec.x.semantic == Semantic::Count;
    // Two or three whole numbers leave no room for the padding between whole ticks: the axis
    // then ends on the data.
    let xt = extended_wilkinson_opts(padded_lo, xhi + xpad, 6.0, whole)
        .or_else(|| extended_wilkinson_opts(xlo, xhi, 6.0, whole))
        .ok_or(ChartError::DomainCollapsed {
            field: spec.x.field.clone(),
        })?;
    let (lo, hi) = y_domain(&[&yv], &spec.y.field, false)?;
    let (t, labels) = y_ticks(lo, hi, spec.y.semantic, &spec.y.field)?;
    let frame = layout::frame(spec.width, spec.height, &labels, false);
    let ys = Linear::new(t.lmin, t.lmax(), frame.y0 + frame.ph, frame.y0);
    let xs = Linear::new(xt.lmin, xt.lmax(), frame.x0, frame.x0 + frame.pw);

    let mut svg = Svg::open(spec.width, spec.height, &spec.title, Some(manifest));
    chrome(&mut svg, &frame, &spec.title, data8);
    y_grid(&mut svg, &frame, &t, &labels, &ys);
    x_axis_linear(&mut svg, &frame, &xt, spec.x.semantic, &xs);

    let mut seen = std::collections::BTreeSet::new();
    for (x, y) in xv.iter().zip(&yv) {
        let px = xs.map(*x);
        let py = ys.map(*y);
        let key = ((px * 100.0).round() as i64, (py * 100.0).round() as i64);
        if seen.insert(key) {
            svg.dot(px, py, 3.0, palette::categorical(0), Some(0.72));
        }
    }
    Ok(svg.close())
}

/// A heatmap fill, quantized onto the legend's own bins — cells and legend
/// share ONE scale (the legend swore « never a gradient »; the cells keep
/// the same promise).
enum HeatFill {
    /// Diverging (delta) — the bin index IS the per-mode CSS class.
    Div(usize),
    /// Sequential (viridis · perceptually uniform, legible on both
    /// surfaces) — a quantized inline fill.
    Seq(String),
}

fn heat_fill(v: f64, min: f64, max: f64, sem: Semantic) -> HeatFill {
    if sem == Semantic::Delta {
        let m = min.abs().max(max.abs());
        let t = if m <= 0.0 { 0.5 } else { 0.5 + v / (2.0 * m) };
        HeatFill::Div(palette::diverging_bin(t))
    } else {
        let span = max - min;
        let t = if span <= 0.0 { 0.5 } else { (v - min) / span };
        let bin = palette::diverging_bin(t); // same bin count · shared law
        HeatFill::Seq(palette::viridis(
            (bin as f64 + 0.5) / palette::DIVERGING_BINS as f64,
        ))
    }
}

fn paint_cell(svg: &mut Svg, x: f64, y: f64, w: f64, h: f64, fill: &HeatFill) {
    match fill {
        HeatFill::Div(bin) => svg.cell_bin(x, y, w, h, *bin),
        HeatFill::Seq(hex) => svg.cell_soft(x, y, w, h, hex),
    }
}

/// Discrete swatch legend strip (never a gradient · §3bis) + min/max labels.
fn heat_legend(svg: &mut Svg, frame: &Frame, vmin: f64, vmax: f64, sem: Semantic) {
    // Discrete swatch legend (never a gradient · §3bis) + min/max labels.
    let ly = frame.y0 - 10.0;
    let mut lx = frame.x0;
    let min_l = fmt::label(vmin, sem);
    svg.text(
        lx,
        ly + 1.0,
        &min_l,
        10.0,
        palette::INK_SOFT,
        Anchor::Start,
        None,
    );
    lx += metrics::measure(&min_l, 10.0) + 6.0;
    // One swatch per shared bin — the exact classes/fills the cells wear.
    for bin in 0..palette::DIVERGING_BINS {
        let tt = (bin as f64 + 0.5) / palette::DIVERGING_BINS as f64;
        let v = vmin + tt * (vmax - vmin);
        paint_cell(svg, lx, ly - 7.0, 14.0, 9.0, &heat_fill(v, vmin, vmax, sem));
        lx += 14.0;
    }
    lx += 6.0;
    svg.text(
        lx,
        ly + 1.0,
        &fmt::label(vmax, sem),
        10.0,
        palette::INK_SOFT,
        Anchor::Start,
        None,
    );
}

/// Heatmap · category × category → quantity color (step × run flakiness).
/// The value channel is `spec.color`. Missing cells get an EXPLICIT no-data
/// fill (philosophy law 6 · never silent-skip).
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn heatmap(
    spec: &ChartSpec,
    rows: &[Row],
    manifest: &str,
    data8: &str,
) -> Result<String, ChartError> {
    let val_ch = spec.color.as_ref().ok_or(ChartError::InvalidSpec {
        reason: "heatmap requires a color channel carrying the value field".to_owned(),
    })?;
    let xc = data::string_column(rows, &spec.x.field)?;
    let yc = data::string_column(rows, &spec.y.field)?;
    let vv = data::numeric_column(rows, &val_ch.field)?;
    let xcats = uniq_ordered(&xc);
    let ycats = uniq_ordered(&yc);
    let (vmin, vmax) = data::extent(&vv).ok_or(ChartError::EmptyData)?;

    let ylabels = row_labels(&ycats, spec.width);
    let frame = layout::frame(spec.width, spec.height, &ylabels, true);
    let mut svg = Svg::open(spec.width, spec.height, &spec.title, Some(manifest));
    chrome(&mut svg, &frame, &spec.title, data8);

    let nx = xcats.len().max(1) as f64;
    let ny = ycats.len().max(1) as f64;
    let cw = frame.pw / nx;
    let ch = frame.ph / ny;

    // No-data base: one explicit backdrop under the cells.
    svg.nodata(frame.x0, frame.y0, frame.pw, frame.ph);

    let mut filled = std::collections::BTreeSet::new();
    for ((x, y), v) in xc.iter().zip(&yc).zip(&vv) {
        let xi = xcats.iter().position(|c| c == x).unwrap_or(0);
        let yi = ycats.iter().position(|c| c == y).unwrap_or(0);
        if filled.insert((xi, yi)) {
            paint_cell(
                &mut svg,
                frame.x0 + cw * (xi as f64),
                frame.y0 + ch * (yi as f64),
                cw,
                ch,
                &heat_fill(*v, vmin, vmax, val_ch.semantic),
            );
        }
    }

    let band = Band::new(xcats.len(), frame.x0, frame.x0 + frame.pw);
    category_labels(&mut svg, &frame, &xcats, &band);
    // A row too thin for its name leaves the next ones unnamed rather than over it.
    let every = ((LABEL_PX + 2.0) / ch).ceil().max(1.0) as usize;
    for (i, label) in ylabels.iter().enumerate().step_by(every) {
        svg.text(
            frame.x0 - 8.0,
            frame.y0 + ch * (i as f64 + 0.5) + LABEL_PX * 0.34,
            label,
            LABEL_PX,
            palette::INK_SOFT,
            Anchor::End,
            None,
        );
    }

    heat_legend(&mut svg, &frame, vmin, vmax, val_ch.semantic);
    Ok(svg.close())
}
