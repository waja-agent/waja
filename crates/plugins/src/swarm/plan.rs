use super::ROLES;
use waja_util::{Error, Result};

pub struct Plan<'a> {
    pub roles: Vec<&'static str>,
    pub task: &'a str,
    pub dynamic: bool,
    pub agents: usize,
    pub depth: usize,
    pub budget: usize,
    pub tree: &'a str,
}

pub fn parse(text: &str) -> Result<Option<Plan<'_>>> {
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
            // Preserve the worker role IDs used by existing sessions and the relay.
            let aliases = ["Analyst", "Lead", "Reviewer", "Developer", "Researcher", "Designer"];
            let Some((role, _)) = ROLES
                .into_iter()
                .zip(aliases)
                .find_map(|(role, alias)| (role.0 == word || alias.eq_ignore_ascii_case(word)).then_some(role))
            else {
                return Err(Error::Runtime(if english {
                    format!("Unknown team member {word}")
                } else {
                    format!("ไม่พบสมาชิก {word}")
                }));
            };
            if !roles.contains(&role) {
                roles.push(role);
            }
        }
    }
    if roles.is_empty() || task.trim().is_empty() {
        return Err(Error::Runtime(if english {
            "Choose members and enter the task on the next line.".into()
        } else {
            "เลือกสมาชิกและระบุงานในบรรทัดถัดไป".into()
        }));
    }
    if roles.len() > 1 {
        roles.retain(|name| *name != "หัวหน้าทีม");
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
    #[test]
    fn english_headers_keep_the_same_worker_roles_and_limits() {
        let p=parse("@team Auto Lead Analyst Reviewer Developer Researcher Designer agents=32 depth=5 budget=64 worktree=required\nCheck changes").unwrap().unwrap();
        assert_eq!(p.roles, ["นักวิเคราะห์", "ผู้ตรวจสอบ", "นักพัฒนา", "นักวิจัย", "นักออกแบบ"]);
        assert!(p.dynamic);
        assert_eq!((p.agents, p.depth, p.task), (32, 5, "Check changes"));
        assert_eq!(
            parse("@team Sequential Developer Reviewer agents=8\nPlan")
                .unwrap()
                .unwrap()
                .agents,
            1
        );
        assert!(parse("@team Parallel Analyst depth=6\nCheck").is_err());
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
            assert!(parse(&format!("@ทีม อัตโนมัติ นักวิจัย {bad}\ntest")).is_err());
        }
        let old = parse("@ทีม พร้อมกัน นักวิจัย\ntest").unwrap().unwrap();
        assert_eq!((old.agents, old.depth, old.budget, old.tree), (4, 1, 16, "shared"));
        let new = parse("@ทีม อัตโนมัติ นักวิจัย agents=32 depth=5 budget=128\ntest")
            .unwrap()
            .unwrap();
        assert_eq!((new.agents, new.depth, new.budget, new.tree), (32, 5, 128, "auto"));
    }
}
