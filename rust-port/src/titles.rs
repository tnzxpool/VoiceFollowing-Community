//! Classify text entries and explicit YouTube URLs without network searches.
use crate::text::{validate_text, TextError};
use crate::youtube::video_id;

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    ArtistAndTitle {
        artist: String,
        title: String,
    },
    ArtistTitleUrl {
        artist: String,
        title: String,
        youtube_url: String,
    },
    TitleOnly(String),
    NeedsResolution(String),
}
#[derive(Debug, PartialEq, Eq)]
pub enum ListError {
    Text(TextError),
    TooManyLines,
    Empty,
}

pub fn parse(input: &str) -> Result<Vec<Entry>, ListError> {
    validate_text(input, 10_000, true).map_err(ListError::Text)?;
    if input.lines().count() > 100 {
        return Err(ListError::TooManyLines);
    }
    let mut entries = Vec::new();
    for raw in input.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        validate_text(line, 2300, false).map_err(ListError::Text)?;
        let mut fields = line.split('|');
        let label = fields.next().unwrap_or("").trim();
        let url = fields.next().map(str::trim);
        if fields.next().is_some() || label.is_empty() {
            entries.push(Entry::NeedsResolution(line.to_owned()));
            continue;
        }
        let split = ['-', '–', '—']
            .iter()
            .filter_map(|separator| {
                label.match_indices(*separator).find_map(|(i, c)| {
                    let before = &label[..i];
                    let after = &label[i + c.len()..];
                    if before.chars().last().is_some_and(char::is_whitespace)
                        && after.chars().next().is_some_and(char::is_whitespace)
                    {
                        Some((i, before.trim(), after.trim()))
                    } else {
                        None
                    }
                })
            })
            .min_by_key(|x| x.0);
        if let Some((_, artist, title)) = split {
            if artist.is_empty() || title.is_empty() {
                entries.push(Entry::NeedsResolution(line.to_owned()));
                continue;
            }
            validate_text(artist, 100, false).map_err(ListError::Text)?;
            validate_text(title, 150, false).map_err(ListError::Text)?;
            let entry = if let Some(url) = url {
                if video_id(url).is_none() {
                    Entry::NeedsResolution(line.to_owned())
                } else {
                    Entry::ArtistTitleUrl {
                        artist: artist.to_owned(),
                        title: title.to_owned(),
                        youtube_url: url.to_owned(),
                    }
                }
            } else {
                Entry::ArtistAndTitle {
                    artist: artist.to_owned(),
                    title: title.to_owned(),
                }
            };
            entries.push(entry);
        } else {
            if url.is_some() {
                entries.push(Entry::NeedsResolution(line.to_owned()));
            } else {
                validate_text(label, 150, false).map_err(ListError::Text)?;
                entries.push(Entry::TitleOnly(label.to_owned()));
            }
        }
    }
    if entries.is_empty() {
        return Err(ListError::Empty);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_order_and_multiple_languages() {
        assert_eq!(
            parse("# serata\nArtista Demo - Brano Esempio\n東京の歌\n김 - 노래").unwrap(),
            vec![
                Entry::ArtistAndTitle {
                    artist: "Artista Demo".into(),
                    title: "Brano Esempio".into()
                },
                Entry::TitleOnly("東京の歌".into()),
                Entry::ArtistAndTitle {
                    artist: "김".into(),
                    title: "노래".into()
                }
            ]
        );
    }
    #[test]
    fn does_not_split_hyphenated_names() {
        assert_eq!(
            parse("Alfa-Beta Demo – Melodia É").unwrap(),
            vec![Entry::ArtistAndTitle {
                artist: "Alfa-Beta Demo".into(),
                title: "Melodia É".into()
            }]
        );
    }
    #[test]
    fn explicit_urls_wait_for_a_dedicated_validator() {
        assert!(matches!(
            &parse("Artista - Brano | https://example.com").unwrap()[0],
            Entry::NeedsResolution(_)
        ));
    }
    #[test]
    fn explicit_youtube_url_is_selected_without_network() {
        assert_eq!(
            parse("Artista - Brano | https://youtu.be/AbCdEf12345").unwrap(),
            vec![Entry::ArtistTitleUrl {
                artist: "Artista".into(),
                title: "Brano".into(),
                youtube_url: "https://youtu.be/AbCdEf12345".into()
            }]
        );
        assert!(matches!(
            &parse("Brano | https://youtu.be/AbCdEf12345").unwrap()[0],
            Entry::NeedsResolution(_)
        ));
    }
    #[test]
    fn rejects_too_many_lines_and_control_characters() {
        assert_eq!(
            parse(&vec!["a"; 101].join("\n")),
            Err(ListError::TooManyLines)
        );
        assert_eq!(
            parse("Buono\u{202e}male"),
            Err(ListError::Text(TextError::ForbiddenCharacter))
        );
    }
}
