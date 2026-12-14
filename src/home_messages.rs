use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::Path,
};

const DEFAULTS: &str = include_str!("../resources/home_messages.json");

pub fn pick(data: &Path) -> String {
    let file = data.join("home_messages.json");
    let messages = match fs::read_to_string(&file) {
        Ok(contents) => parse(&contents),
        Err(error) => {
            if error.kind() == ErrorKind::NotFound {
                let _ = write_defaults(data, &file);
            }
            Vec::new()
        }
    };
    let messages = if messages.is_empty() {
        parse(DEFAULTS)
    } else {
        messages
    };
    let index = uuid::Uuid::new_v4().as_u128() % messages.len() as u128;
    messages
        .into_iter()
        .nth(index as usize)
        .expect("nonempty home messages")
}

fn parse(contents: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(contents.trim_start_matches('\u{feff}'))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|message| {
            let trimmed = message.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
        .collect()
}

fn write_defaults(data: &Path, file: &Path) -> std::io::Result<()> {
    fs::create_dir_all(data)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(file)?
        .write_all(DEFAULTS.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_launch_creates_editable_defaults_and_preserves_user_edits() {
        let data = std::env::temp_dir().join(format!("jiudown-home-{}", uuid::Uuid::new_v4()));
        let file = data.join("home_messages.json");
        assert!(parse(DEFAULTS).contains(&pick(&data)));
        assert_eq!(fs::read_to_string(&file).unwrap(), DEFAULTS);

        let edited = "\u{feff}[\"  自定义首页  \", \"\"]";
        fs::write(&file, edited).unwrap();
        assert_eq!(pick(&data), "自定义首页");
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);

        for invalid in ["{invalid", "[\"   \"]"] {
            fs::write(&file, invalid).unwrap();
            assert!(parse(DEFAULTS).contains(&pick(&data)));
            assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        }
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&data).unwrap();
    }
}
