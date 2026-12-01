//! The Suite page's lines: servers, projects and jobs from Halite CI/CD in words a person
//! reads at a glance (and a screen reader reads out), with a tone for the dot beside them.

use halite_app_net::Dashboard;
use halite_app_net::api::{Job, Project, Server};

/// The dot's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Nothing to say.
    Neutral = 0,
    /// Online, succeeded.
    Good = 1,
    /// In progress.
    Busy = 2,
    /// Offline, failed, lost.
    Bad = 3,
}

/// One line: a title, a detail and a tone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The first line.
    pub title: String,
    /// The second line.
    pub detail: String,
    /// The dot.
    pub tone: Tone,
}

/// How long ago `then` was, from `now` (unix seconds).
#[must_use]
pub fn ago(now: u64, then: u64) -> String {
    let s = now.saturating_sub(then);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

fn tone_of(state: &str) -> Tone {
    match state {
        "succeeded" => Tone::Good,
        "sent" | "running" => Tone::Busy,
        "failed" | "lost" | "abandoned" => Tone::Bad,
        _ => Tone::Neutral,
    }
}

fn server(s: &Server, now: u64) -> Line {
    let detail = match (s.online, &s.agent_version, s.last_seen) {
        (true, Some(v), _) => format!("Online, agent {v}"),
        (true, None, _) => "Online".into(),
        (false, _, Some(seen)) => format!("Offline, last seen {}", ago(now, seen)),
        (false, _, None) => "Offline".into(),
    };
    Line { title: s.name.clone(), detail, tone: if s.online { Tone::Good } else { Tone::Bad } }
}

fn project(p: &Project, now: u64) -> Line {
    let version =
        p.current_version.as_deref().map_or_else(|| "Not deployed".to_owned(), |v| format!("Version {v}"));
    let (last, tone) = match &p.last_deploy {
        Some(d) => (format!(", last deploy {} {}", d.outcome, ago(now, d.at)), tone_of(&d.outcome)),
        None => (String::new(), Tone::Neutral),
    };
    Line { title: p.name.clone(), detail: format!("{version} on {}{last}", p.server), tone }
}

fn job(j: &Job, now: u64) -> Line {
    let kind = if j.kind == "rollback" { "Rollback to" } else { "Deploy" };
    Line {
        title: format!("{}: {kind} {}", j.project, j.version),
        detail: format!("{}, by {}, {}", capitalised(&j.state), j.by, ago(now, j.started_at)),
        tone: tone_of(&j.state),
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// The three lists.
#[must_use]
pub fn lines(d: &Dashboard, now: u64) -> (Vec<Line>, Vec<Line>, Vec<Line>) {
    (
        d.servers.iter().map(|s| server(s, now)).collect(),
        d.projects.iter().map(|p| project(p, now)).collect(),
        d.jobs.iter().map(|j| job(j, now)).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use halite_app_net::api::LastDeploy;

    #[test]
    fn times_read_naturally() {
        assert_eq!(ago(1000, 990), "just now");
        assert_eq!(ago(1000, 2000), "just now", "a server clock ahead of the phone");
        assert_eq!(ago(10_000, 10_000 - 300), "5 min ago");
        assert_eq!(ago(100_000, 100_000 - 7200), "2 h ago");
        assert_eq!(ago(200_000, 200_000 - 90_000), "yesterday");
        assert_eq!(ago(1_000_000, 1_000_000 - 3 * 86_400), "3 days ago");
    }

    #[test]
    fn lines_say_what_matters() {
        let now = 100_000;
        let d = Dashboard {
            servers: vec![
                Server {
                    name: "a".into(),
                    online: true,
                    agent_version: Some("1.1.0".into()),
                    last_seen: Some(now),
                },
                Server { name: "b".into(), online: false, agent_version: None, last_seen: Some(now - 600) },
            ],
            projects: vec![
                Project {
                    name: "vc".into(),
                    server: "a".into(),
                    current_version: Some("1.4.2".into()),
                    last_deploy: Some(LastDeploy {
                        job_id: "9".into(),
                        at: now - 3600,
                        outcome: "failed".into(),
                    }),
                },
                Project { name: "new".into(), server: "b".into(), current_version: None, last_deploy: None },
            ],
            jobs: vec![Job {
                id: "9".into(),
                project: "vc".into(),
                kind: "rollback".into(),
                version: "1.4.1".into(),
                state: "running".into(),
                by: "owner".into(),
                started_at: now - 30,
                finished_at: None,
            }],
        };
        let (servers, projects, jobs) = lines(&d, now);
        assert_eq!(servers[0].detail, "Online, agent 1.1.0");
        assert_eq!(
            servers[1],
            Line { title: "b".into(), detail: "Offline, last seen 10 min ago".into(), tone: Tone::Bad }
        );
        assert_eq!(projects[0].detail, "Version 1.4.2 on a, last deploy failed 1 h ago");
        assert_eq!(projects[0].tone, Tone::Bad);
        assert_eq!(projects[1].detail, "Not deployed on b");
        assert_eq!(jobs[0].title, "vc: Rollback to 1.4.1");
        assert_eq!(jobs[0].detail, "Running, by owner, just now");
        assert_eq!(jobs[0].tone, Tone::Busy);
    }
}
