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
    let Some(header) = text.strip_prefix("@ทีม ") else {
        return Ok(None);
    };
    let (line, task) = header.split_once('\n').unwrap_or((header, ""));
    let mut words = line.split_whitespace();
    let mode = words.next().unwrap_or_default();
    if !matches!(mode, "พร้อมกัน" | "ทีละคน" | "อัตโนมัติ") {
        return Err(Error::Runtime("เลือก อัตโนมัติ พร้อมกัน หรือ ทีละคน".into()));
    }
    let dynamic = mode == "อัตโนมัติ";
    let mut roles = vec![];
    let mut options = std::collections::BTreeMap::new();
    for word in words {
        if let Some((key, value)) = word.split_once('=') {
            if !matches!(key, "agents" | "depth" | "budget" | "worktree") || options.insert(key, value).is_some() {
                return Err(Error::Runtime(format!("ตรวจการตั้งค่า {key}")));
            }
        } else {
            let Some(&(role, _)) = ROLES.iter().find(|(name, _)| *name == word) else {
                return Err(Error::Runtime(format!("ไม่พบสมาชิก {word}")));
            };
            if !roles.contains(&role) {
                roles.push(role);
            }
        }
    }
    if roles.is_empty() || task.trim().is_empty() {
        return Err(Error::Runtime("เลือกสมาชิกและระบุงานในบรรทัดถัดไป".into()));
    }
    if roles.len() > 1 {
        roles.retain(|name| *name != "หัวหน้าทีม");
    }
    // Old drafts retain their one-level/shared-folder semantics.
    let legacy = !dynamic && options.is_empty();
    let number = |key: &str, default: usize, min: usize, max: usize| -> Result<usize> {
        match options.get(key) {
            None => Ok(default),
            Some(value) => value
                .parse()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| Error::Runtime(format!("{key} ต้องอยู่ระหว่าง {min}–{max}"))),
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
        return Err(Error::Runtime("worktree ต้องเป็น auto, required หรือ shared".into()));
    }
    if !dynamic && budget < roles.len() {
        return Err(Error::Runtime("งบงานน้อยกว่าจำนวนสมาชิก".into()));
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
