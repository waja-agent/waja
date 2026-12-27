use super::Hand;
use waja_ext::agents::files::BUILTIN;
use waja_util::{Error, Result};

/// What headers called the agents of Waja before there were agents, in the order of [`BUILTIN`]. The
/// names stand for these also when the user has given them others.
const NAMES: [&str; 6] = ["นักวิเคราะห์", "หัวหน้าทีม", "ผู้ตรวจสอบ", "นักพัฒนา", "นักวิจัย", "นักออกแบบ"];

/// The ids of those that a worker may send out, as its leader gives them with a comma between them, and
/// whether they are the digits of a leader from before agents: the places in [`BUILTIN`].
pub fn members(team: &str) -> (Vec<&str>, bool) {
    let old = team.bytes().all(|b| b.is_ascii_digit());
    let id = |digit: u8| BUILTIN.get(usize::from(digit - b'0')).copied().unwrap_or_default();
    let ids = if old {
        team.bytes().map(id).collect()
    } else {
        team.split(',').collect()
    };
    (ids, old)
}

pub struct Plan<'a> {
    pub roles: Vec<Hand>,
    pub task: &'a str,
    pub dynamic: bool,
    pub agents: usize,
    pub depth: usize,
    pub budget: usize,
    pub tree: &'a str,
}

/// What a header says of a member that is not there.
enum Missing<'a> {
    /// It is an error.
    Refused,
    /// The team goes on without it, and its id is put here.
    Left(&'a mut Vec<String>),
    /// It keeps its place, called as it was written, to read back what a team did.
    Written,
}

/// Whether the message begins with the header of a team.
pub fn headed(text: &str) -> bool {
    text.starts_with("@ทีม ") || text.starts_with("@team ")
}

/// The team that the user asks for in this message, if it does. Each of its members has to be there.
pub fn parse<'a>(text: &'a str, hands: &[Hand]) -> Result<Option<Plan<'a>>> {
    read(text, hands, Missing::Refused)
}

/// The team of a message as it went out, each member in its place.
pub fn past<'a>(text: &'a str, hands: &[Hand]) -> Option<Plan<'a>> {
    read(text, hands, Missing::Written).ok().flatten()
}

/// The team that a chat kept, whose header is put in front of the message: without those of its members
/// that are not there any more, and their ids.
pub fn kept<'a>(text: &'a str, hands: &[Hand]) -> (Result<Option<Plan<'a>>>, Vec<String>) {
    let mut gone = vec![];
    let plan = read(text, hands, Missing::Left(&mut gone));
    (plan, gone)
}

fn read<'a>(text: &'a str, hands: &[Hand], mut missing: Missing<'_>) -> Result<Option<Plan<'a>>> {
    let english = text.starts_with("@team ");
    let Some(header) = text.strip_prefix("@ทีม ").or_else(|| text.strip_prefix("@team ")) else {
        return Ok(None);
    };
    let (line, task) = header.split_once('\n').unwrap_or((header, ""));
    let mut words = line.split_whitespace();
    let mode = match words.next().unwrap_or_default() {
        "Auto" | "auto" => "อัตโนมัติ",
        "Parallel" | "parallel" => "พร้อมกัน",
        "Sequential" | "sequential" => "ทีละคน",
        mode => mode,
    };
    if !matches!(mode, "พร้อมกัน" | "ทีละคน" | "อัตโนมัติ") {
        return Err(Error::Runtime(if english {
            "Choose Auto, Parallel or Sequential.".into()
        } else {
            "เลือก อัตโนมัติ พร้อมกัน หรือ ทีละคน".into()
        }));
    }
    let dynamic = mode == "อัตโนมัติ";
    let mut roles = vec![];
    let mut options = std::collections::BTreeMap::new();
    for word in words {
        if let Some((key, value)) = word.split_once('=') {
            if !matches!(key, "agents" | "depth" | "budget" | "worktree") || options.insert(key, value).is_some() {
                return Err(Error::Runtime(if english {
                    format!("Check the {key} setting.")
                } else {
                    format!("ตรวจการตั้งค่า {key}")
                }));
            }
        } else {
            let named = NAMES.iter().position(|name| *name == word);
            let id = named.map_or_else(|| word.to_ascii_lowercase(), |n| BUILTIN[n].into());
            let hand = match hands.iter().find(|hand| hand.id == id) {
                Some(hand) => hand.clone(),
                None => match &mut missing {
                    Missing::Refused => {
                        return Err(Error::Runtime(if english {
                            format!("Unknown team member {word}")
                        } else {
                            format!("ไม่พบสมาชิก {word}")
                        }));
                    }
                    Missing::Left(gone) => {
                        if !gone.contains(&id) {
                            gone.push(id);
                        }
                        continue;
                    }
                    Missing::Written => Hand {
                        id,
                        name: word.into(),
                        job: String::new(),
                        model: Default::default(),
                        runs: Default::default(),
                    },
                },
            };
            if !roles.iter().any(|other: &Hand| other.id == hand.id) {
                roles.push(hand);
            }
        }
    }
    // one that is gone counts too: the lead does not come in for it
    let left = match &missing {
        Missing::Left(gone) => gone.len(),
        _ => 0,
    };
    if roles.len() + left > 1 {
        roles.retain(|hand| hand.id != "lead");
        if let Missing::Left(gone) = &mut missing {
            gone.retain(|id| id != "lead");
        }
    }
    if roles.is_empty() || task.trim().is_empty() {
        return Err(Error::Runtime(if english {
            "Choose members and enter the task on the next line.".into()
        } else {
            "เลือกสมาชิกและระบุงานในบรรทัดถัดไป".into()
        }));
    }
    // Old drafts retain their one-level/shared-folder semantics.
    let legacy = !dynamic && options.is_empty();
    let number = |key: &str, default: usize, min: usize, max: usize| -> Result<usize> {
        match options.get(key) {
            None => Ok(default),
            Some(value) => value.parse().ok().filter(|n| (min..=max).contains(n)).ok_or_else(|| {
                Error::Runtime(if english {
                    format!("{key} must be between {min} and {max}")
                } else {
                    format!("{key} ต้องอยู่ระหว่าง {min}–{max}")
                })
            }),
        }
    };
    let agents = number("agents", 4, 1, 32)?;
    let depth = number("depth", if legacy { 1 } else { 3 }, 3, 5)?;
    let budget = number("budget", if legacy { 16 } else { 32 }, 1, 128)?;
    let tree = options
        .get("worktree")
        .copied()
        .unwrap_or(if legacy { "shared" } else { "auto" });
    if !matches!(tree, "auto" | "required" | "shared") {
        return Err(Error::Runtime(if english {
            "Use auto, required or shared for worktree.".into()
        } else {
            "worktree ต้องเป็น auto, required หรือ shared".into()
        }));
    }
    if !dynamic && budget < roles.len() {
        return Err(Error::Runtime(if english {
            "The task budget is smaller than the team.".into()
        } else {
            "งบงานน้อยกว่าจำนวนสมาชิก".into()
        }));
    }
    Ok(Some(Plan {
        roles,
        task,
        dynamic,
        agents: if mode == "ทีละคน" { 1 } else { agents },
        depth,
        budget,
        tree,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use waja_protocol::{ModelChoice, Runs};

    fn hand(id: &str, name: &str) -> Hand {
        Hand {
            id: id.into(),
            name: name.into(),
            job: String::new(),
            model: ModelChoice::default(),
            runs: Runs::default(),
        }
    }

    /// The agents of Waja, with the names of the old roles.
    fn six() -> Vec<Hand> {
        BUILTIN
            .into_iter()
            .zip(NAMES)
            .map(|(id, name)| hand(id, name))
            .collect()
    }

    fn names<'a>(plan: &'a Plan<'_>) -> Vec<&'a str> {
        plan.roles.iter().map(|hand| hand.name.as_str()).collect()
    }

    #[test]
    fn english_headers_keep_the_same_worker_roles_and_limits() {
        let p=parse("@team Auto Lead Analyst Reviewer Developer Researcher Designer agents=32 depth=5 budget=64 worktree=required\nCheck changes", &six()).unwrap().unwrap();
        assert_eq!(names(&p), ["นักวิเคราะห์", "ผู้ตรวจสอบ", "นักพัฒนา", "นักวิจัย", "นักออกแบบ"]);
        assert!(p.dynamic);
        assert_eq!((p.agents, p.depth, p.task), (32, 5, "Check changes"));
        assert_eq!(
            parse("@team Sequential Developer Reviewer agents=8\nPlan", &six())
                .unwrap()
                .unwrap()
                .agents,
            1
        );
        assert!(parse("@team Parallel Analyst depth=6\nCheck", &six()).is_err());
    }

    #[test]
    fn strict_limits_and_legacy_defaults() {
        for bad in [
            "agents=0",
            "agents=33",
            "agents=2 agents=3",
            "depth=2",
            "depth=6",
            "budget=0",
            "budget=129",
            "worktree=yes",
            "extra=1",
        ] {
            assert!(parse(&format!("@ทีม อัตโนมัติ นักวิจัย {bad}\ntest"), &six()).is_err());
        }
        let old = parse("@ทีม พร้อมกัน นักวิจัย\ntest", &six()).unwrap().unwrap();
        assert_eq!((old.agents, old.depth, old.budget, old.tree), (4, 1, 16, "shared"));
        let new = parse("@ทีม อัตโนมัติ นักวิจัย agents=32 depth=5 budget=128\ntest", &six())
            .unwrap()
            .unwrap();
        assert_eq!((new.agents, new.depth, new.budget, new.tree), (32, 5, 128, "auto"));
    }

    #[test]
    fn an_id_of_any_agent_joins_a_team() {
        let mut hands = six();
        hands.push(hand("k3x9ab", "เลขา ยอดขาย"));
        let plan = parse("@ทีม อัตโนมัติ k3x9ab นักวิจัย DEVELOPER K3X9AB developer\ntest", &hands);
        let plan = plan.unwrap().unwrap();
        let ids: Vec<_> = plan.roles.iter().map(|hand| hand.id.as_str()).collect();
        assert_eq!(ids, ["k3x9ab", "researcher", "developer"]);
        assert_eq!(names(&plan)[0], "เลขา ยอดขาย");
        // the name that the user gave is no word of a header: it may have a blank in it
        for (header, why) in [
            ("@ทีม อัตโนมัติ เลขา\ntest", "ไม่พบสมาชิก เลขา"),
            ("@team Auto nobody\ntest", "Unknown team member nobody"),
        ] {
            assert_eq!(parse(header, &hands).err().unwrap().to_string(), why);
        }
        // an old name stands for the agent, whatever it is called now
        hands[0].name = "Ann".into();
        let plan = parse("@ทีม อัตโนมัติ นักวิเคราะห์\ntest", &hands).unwrap().unwrap();
        assert_eq!(names(&plan), ["Ann"]);
        // the leader leads others, under any name
        let plan = parse("@ทีม อัตโนมัติ lead\ntest", &hands).unwrap().unwrap();
        assert_eq!(names(&plan), ["หัวหน้าทีม"]);
        let plan = parse("@ทีม อัตโนมัติ หัวหน้าทีม analyst\ntest", &hands).unwrap().unwrap();
        assert_eq!(names(&plan), ["Ann"]);
    }

    #[test]
    fn a_kept_team_is_what_is_left_of_it() {
        let read = |members: &str| {
            let text = format!("@ทีม พร้อมกัน {members} agents=2\ntest");
            let (plan, gone) = kept(&text, &six());
            let plan = plan.ok().flatten();
            let names = plan.map(|plan| names(&plan).join(" "));
            (names.unwrap_or_default(), gone.join(" "))
        };
        let told = |left: &str, gone: &str| (left.to_string(), gone.to_string());
        assert_eq!(read("นักวิจัย analyst"), told("นักวิจัย นักวิเคราะห์", ""));
        assert_eq!(read("helper นักวิจัย HELPER other"), told("นักวิจัย", "helper other"));
        assert_eq!(read("helper"), told("", "helper"));
        assert_eq!(read("lead"), told("หัวหน้าทีม", ""));
        assert_eq!(read("lead helper"), told("", "helper"));
        // the lead is no member of a team of several, so nobody misses it there
        let (_, gone) = kept("@ทีม อัตโนมัติ หัวหน้าทีม analyst\ntest", &six()[..1]);
        assert!(gone.is_empty(), "{gone:?}");
        // an old name is told as the agent that it stands for
        let (_, gone) = kept("@ทีม อัตโนมัติ นักวิจัย\ntest", &six()[..4]);
        assert_eq!(gone, ["researcher"]);
    }

    #[test]
    fn the_old_digits_of_a_member_are_the_six_roles() {
        let (_, team) = "abc:03".split_once(':').unwrap();
        assert_eq!(members(team), (vec!["analyst", "developer"], true));
        assert_eq!(members("012345"), (BUILTIN.to_vec(), true));
        assert_eq!(members("developer,k3x9ab"), (vec!["developer", "k3x9ab"], false));
        for wrong in ["6", "0,3", "analyst,"] {
            let (ids, _) = members(wrong);
            assert!(!ids.iter().all(|id| six().iter().any(|hand| hand.id == *id)), "{wrong}");
        }
    }
}
