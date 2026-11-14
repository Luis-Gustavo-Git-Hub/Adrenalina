//! Shared, duration-weighted game totals. UI callers only use in-memory values.
use super::fps_source::SessionSummary;
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Debug)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
}
static LIBRARY: OnceLock<RwLock<Vec<Identity>>> = OnceLock::new();
pub fn register(games: Vec<Identity>) {
    if let Ok(mut library) = LIBRARY.get_or_init(Default::default).write() {
        *library = games;
    }
}
fn normalize(value: &str) -> String {
    value
        .trim_end_matches(".exe")
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn resolve(name: &str) -> Option<Identity> {
    let library = LIBRARY.get_or_init(Default::default).read().ok()?;
    resolve_from(&library, name)
}
fn resolve_from(library: &[Identity], name: &str) -> Option<Identity> {
    let key = normalize(name);
    if key.is_empty() {
        return None;
    }
    let mut matches = library.iter().filter(|game| {
        normalize(&game.name) == key
            || normalize(&game.id) == key
            || game.aliases.iter().any(|alias| normalize(alias) == key)
    });
    let first = matches.next()?.clone();
    matches.next().is_none().then_some(first)
}
pub fn belongs(session: &SessionSummary, id: &str) -> bool {
    if session.game_id == id {
        return true;
    }
    resolve(&session.game).is_some_and(|game| game.id == id)
}

pub fn latest<'a>(
    sessions: impl IntoIterator<Item = &'a SessionSummary>,
) -> Option<&'a SessionSummary> {
    sessions
        .into_iter()
        .filter(|session| {
            session.duration_seconds.is_finite()
                && session.duration_seconds >= 30.0
                && session.average_fps.is_finite()
                && session.average_fps > 0.0
        })
        .max_by_key(|session| session.started_at)
}

#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub seconds: f64,
    pub average: Option<f64>,
    pub low: Option<f64>,
    pub low_point_one: Option<f64>,
    pub sessions: usize,
    pub last_played: Option<u64>,
}
pub fn aggregate<'a>(sessions: impl IntoIterator<Item = &'a SessionSummary>) -> Totals {
    let mut result = Totals::default();
    let (mut weighted, mut weights, mut sample_weighted, mut sample_count, mut all_have_samples) =
        (0.0, 0.0, 0.0, 0u64, true);
    let (mut low, mut low_point_one) = (0.0, 0.0);
    for session in sessions {
        if !session.duration_seconds.is_finite()
            || session.duration_seconds < 30.0
            || !session.average_fps.is_finite()
            || session.average_fps <= 0.0
        {
            continue;
        }
        let duration = session.duration_seconds;
        result.seconds += duration;
        result.sessions += 1;
        result.last_played = Some(
            result
                .last_played
                .unwrap_or_default()
                .max(session.started_at),
        );
        // Old JSONs remain readable; their saved average and duration provide the weight.
        sample_weighted += session.fps_sum;
        sample_count = sample_count.saturating_add(session.sample_count);
        all_have_samples &=
            session.sample_count > 0 && session.fps_sum.is_finite() && session.fps_sum > 0.0;
        // Duration is the compatible weighting for both new and legacy history.
        weighted += session
            .fps_duration_sum
            .filter(|sum| sum.is_finite() && *sum > 0.0)
            .unwrap_or(session.average_fps * duration);
        weights += duration;
        low += session.one_percent_low * duration;
        low_point_one += session.zero_point_one_percent_low * duration;
    }
    if result.seconds > 0.0 {
        result.average = Some(if all_have_samples {
            sample_weighted / sample_count as f64
        } else {
            weighted / weights
        });
        result.low = Some(low / result.seconds);
        result.low_point_one = Some(low_point_one / result.seconds);
    }
    result
}
pub fn format_duration(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).floor() as u64;
    if seconds < 60.0 && seconds > 0.0 {
        return "Menos de 1 min".into();
    }
    if minutes < 60 {
        return format!("{minutes} min");
    }
    if minutes.is_multiple_of(60) {
        format!("{} h", minutes / 60)
    } else {
        format!("{} h {} min", minutes / 60, minutes % 60)
    }
}
pub fn date(timestamp: u64) -> String {
    gtk::glib::DateTime::from_unix_local(timestamp.min(i64::MAX as u64) as i64)
        .and_then(|date| date.format("%d/%m/%Y %H:%M"))
        .map(|date| date.to_string())
        .unwrap_or_else(|_| "Data indisponível".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_actual_unity_log_name_to_steam_game_without_ambiguous_matches() {
        let game = Identity {
            id: "steam:5377740".into(),
            name: "SlimeBreak Demo".into(),
            aliases: vec!["Slime Split".into(), "Slime Split.x86_64".into()],
        };
        let library = [game.clone()];
        assert_eq!(
            resolve_from(&library, "Slime Split.x86 64").unwrap().id,
            "steam:5377740"
        );
        assert_eq!(
            resolve_from(&library, "Slime Split").unwrap().name,
            "SlimeBreak Demo"
        );
        assert!(resolve_from(&[game.clone(), game], "Slime Split").is_none());
    }
    fn session(seconds: f64, fps: f64) -> SessionSummary {
        SessionSummary {
            duration_seconds: seconds,
            average_fps: fps,
            fps_duration_sum: Some(seconds * fps),
            one_percent_low: fps / 2.0,
            ..Default::default()
        }
    }
    #[test]
    fn weights_sessions_by_duration_and_sums_playtime() {
        let sessions = [session(60.0, 120.0), session(3600.0, 30.0)];
        let totals = aggregate(&sessions);
        assert_eq!(totals.seconds, 3660.0);
        assert_eq!(totals.sessions, 2);
        assert!((totals.average.unwrap() - 31.475409836).abs() < 0.00001);
        assert!((totals.low.unwrap() - 15.737704918).abs() < 0.00001);
    }
    #[test]
    fn old_json_and_empty_history_remain_valid() {
        let mut old = session(120.0, 60.0);
        old.fps_duration_sum = None;
        old.sample_count = 0;
        old.fps_sum = 0.0;
        assert_eq!(aggregate([&old]).average, Some(60.0));
        let empty = aggregate(&[]);
        assert_eq!(empty.average, None);
        assert_eq!(empty.last_played, None);
        assert_eq!(empty.sessions, 0);
        assert_eq!(aggregate([&session(29.9, 200.0)]).average, None);
    }
    #[test]
    fn readable_time() {
        assert_eq!(format_duration(45600.0), "12 h 40 min");
        assert_eq!(format_duration(2700.0), "45 min");
        assert_eq!(format_duration(3600.0), "1 h");
        assert_eq!(format_duration(35.0), "Menos de 1 min");
    }
}
