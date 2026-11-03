use super::{
    ChartPoint, ChartScale, HISTORY_CAPACITY, MonitorHistory, ResourceHistory, SystemTotals,
};
use crate::system::process_monitor::rows::ProcessMetrics;

const MB: f64 = 1024. * 1024.;

#[test]
fn cpu_share_is_scaled_to_the_whole_machine_and_never_exceeds_the_total() {
    let system = SystemTotals {
        cpu_percent: 20.,
        logical_cores: 10,
        ..SystemTotals::default()
    };
    let app = |cpu| ProcessMetrics {
        cpu,
        ..ProcessMetrics::default()
    };
    assert_eq!(system.app_cpu_percent(&app(50.)), 5.);
    assert_eq!(system.app_cpu_percent(&app(900.)), 20.);
}

#[test]
fn history_is_capped_and_keeps_the_newest_samples() {
    let mut history = ResourceHistory::default();
    for sample in 0..HISTORY_CAPACITY + 5 {
        history.push(0., sample as f64);
    }
    let points = history.points(ChartScale::Fixed(HISTORY_CAPACITY as f64 + 4.));
    assert_eq!(points.len(), HISTORY_CAPACITY);
    assert_eq!(points[HISTORY_CAPACITY - 1].other, 1.);
}

#[test]
fn a_background_sample_fills_every_second_it_covers() {
    let system = SystemTotals {
        cpu_percent: 50.,
        logical_cores: 1,
        ..SystemTotals::default()
    };
    let mut history = MonitorHistory::default();
    history.record(&ProcessMetrics::default(), &system, 5);
    history.record(&ProcessMetrics::default(), &system, 1);

    let points = history.cpu.points(ChartScale::Fixed(100.));
    assert_eq!(points.len(), 6);
    assert!(points.iter().all(|point| point.other == 0.5));
}

#[test]
fn chart_points_split_the_app_from_the_rest_of_the_system() {
    let mut history = ResourceHistory::default();
    history.push(25., 75.);
    let expected = ChartPoint {
        app: 0.25,
        other: 0.5,
    };
    assert_eq!(history.points(ChartScale::Fixed(100.)), vec![expected]);
}

#[test]
fn chart_points_stay_inside_the_chart() {
    let mut history = ResourceHistory::default();
    history.push(500., 100.);
    let point = history.points(ChartScale::Fixed(100.))[0];
    assert_eq!(point.app, 1.);
    assert_eq!(point.other, 0.);
}

#[test]
fn auto_scale_fits_the_busiest_sample_but_keeps_quiet_charts_flat() {
    let mut quiet = ResourceHistory::default();
    quiet.push(0., 1024.);
    assert!(quiet.points(ChartScale::Auto)[0].other < 0.1);

    let mut busy = ResourceHistory::default();
    busy.push(0., 10. * MB);
    busy.push(0., 5. * MB);
    let points = busy.points(ChartScale::Auto);
    assert_eq!(points[0].other, 1.);
    assert_eq!(points[1].other, 0.5);
}
