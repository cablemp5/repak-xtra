//! What an update puts in for one property file: its layout (xtra_update_types.rs) and then the step for its class, without UAssetTool.

use crate::xtra_asset_read::Pkg;
use crate::xtra_carry::{Carried, Filter};
use crate::xtra_update_tables::Merged;
use crate::xtra_update_types::{after, After, Layouts, Told};

type Res<T> = Result<T, String>;

#[derive(Debug, PartialEq)]
pub(crate) enum Finish {
    /// the mod's own, in today's layout: these bytes, or None for the mod's as they are. `extra`: the packages only the mod's uses, when they are why
    Own { bytes: Option<Vec<u8>>, extra: Vec<String> },
    /// left out, since the mod changes nothing in it that an update carries
    Game,
    /// the game's copy with the mod's colors on it when `written`, else the mod's own in today's layout, whose colors have no place in the game's
    Carried { bytes: Vec<u8>, written: bool, changed: Vec<String>, notes: Vec<String> },
    /// left out, since the game rebuilt this animation Blueprint after the mod was made
    Rebuilt,
    /// the mod's rows on the game's table
    Table(Merged),
    /// the whole update stops with this reason
    Stops(String),
}

/// `game`: the game's copy, if any. `old`: whether the game rewrote it since the mod (xtra_vfx::stale). An error leaves the file to UAssetTool.
pub(crate) fn finish(rel: &str, class: &str, ours: &[u8], told: Told, game: Option<&[u8]>, old: bool, now: &Layouts, filter: &Filter) -> Res<Finish> {
    let moved = match told {
        Told::Same => None,
        Told::Moved(b, _) => Some(b),
        Told::Failed(why) => return Ok(Finish::Stops(why)),
        Told::Unread => return Err("in no layout there are mappings of".into()),
    };
    let mine = moved.as_deref().unwrap_or(ours);
    match (after(rel, class, game.is_some()), game) {
        (After::Animation, _) if old => Ok(Finish::Rebuilt),
        (After::Table, Some(game)) if old => crate::xtra_update_tables::merge(mine, game, now).map(Finish::Table),
        (After::Carry, Some(game)) => {
            // materials have a route of their own
            if crate::xtra_vfx::kind_of(class) != "blueprint" {
                return Err("a material's class".into());
            }
            match crate::xtra_update_carry::carry(rel, mine, game, now, filter)? {
                (Carried::Swapped { extra, .. }, _) => Ok(Finish::Own { bytes: moved, extra }),
                (Carried::Done { changed, notes, .. }, None) if changed.is_empty() && notes.is_empty() => Ok(Finish::Game),
                (Carried::Done { changed, notes, .. }, bytes) => Ok(Finish::Carried { written: bytes.is_some(), bytes: bytes.unwrap_or_else(|| mine.to_vec()), changed, notes }),
                (Carried::GameUnread { .. }, _) => Err("the game's copy could not be read".into()),
            }
        }
        _ => {
            Pkg::head(mine).ok_or("a package header of no known shape")?;
            Ok(Finish::Own { bytes: moved, extra: vec![] })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::Made;
    use crate::xtra_update_types::tests::built;

    fn file(life: i32) -> Vec<u8> {
        let mut m = Made::new("/Game/A");
        let mut b = vec![0x00, 0x03];
        b.extend(life.to_le_bytes());
        b.extend([0; 4]);
        m.add("A", "Actor", None, b);
        m.write()
    }
    fn ask(rel: &str, class: &str, told: Told, game: bool, old: bool) -> Res<Finish> {
        let now = built(&[("Actor", &[("Life", "Int"), ("TintColor", "Struct<LinearColor>")])], &[]);
        let filter = serde_json::from_value(serde_json::json!({ "includes": ["color"], "excludes": [] })).unwrap();
        let theirs = file(1);
        finish(rel, class, &file(7), told, game.then_some(&theirs[..]), old, &now, &filter)
    }
    fn own(bytes: Option<Vec<u8>>) -> Res<Finish> {
        Ok(Finish::Own { bytes, extra: vec![] })
    }

    #[test]
    fn an_animation_blueprint_is_left_out_only_when_the_game_rebuilt_it_since() {
        for (rel, class) in [("A/ABP_Run.uasset", "AnimBlueprintGeneratedClass"), ("A/Post_Run.uasset", "AnimBlueprintGeneratedClass")] {
            assert_eq!(ask(rel, class, Told::Same, true, true), Ok(Finish::Rebuilt));
            assert_eq!(ask(rel, class, Told::Same, true, false), own(None));
            assert_eq!(ask(rel, class, Told::Same, false, true), own(None), "the game has none to play instead");
        }
        assert_eq!(ask("A/A_Run.uasset", "AnimSequence", Told::Same, true, true), own(None), "an animation is not a Blueprint");
    }

    #[test]
    fn a_layout_that_failed_stops_the_update_and_a_rewrite_goes_in() {
        assert_eq!(ask("A/ABP_Run.uasset", "AnimBlueprintGeneratedClass", Told::Failed("Actor.Life is gone or changed type".into()), true, true), Ok(Finish::Stops("Actor.Life is gone or changed type".into())));
        assert!(ask("A/A_Run.uasset", "AnimSequence", Told::Unread, true, false).is_err());
        assert_eq!(ask("A/A_Run.uasset", "AnimSequence", Told::Moved(file(9), Some(1)), true, false), own(Some(file(9))));
    }

    #[test]
    fn a_blueprint_with_nothing_to_carry_gives_way_to_the_games_and_a_material_is_not_told() {
        assert_eq!(ask("B/BP_X.uasset", "BlueprintGeneratedClass", Told::Same, true, false), Ok(Finish::Game));
        assert_eq!(ask("B/BP_X.uasset", "BlueprintGeneratedClass", Told::Same, false, false), own(None));
        assert!(ask("M/MI_X.uasset", "MaterialInstanceConstant", Told::Same, true, false).is_err());
    }

    #[test]
    fn a_ko_prompt_is_the_games_widget_with_the_mods_colors() {
        let now = built(&[("Actor", &[("Life", "Int"), ("TintColor", "Struct<LinearColor>")])], &[]);
        let filter = serde_json::from_value(serde_json::json!({ "includes": ["color"], "excludes": [] })).unwrap();
        let tinted = |life: i32, tint: f32| {
            let mut m = Made::new("/Game/UI/WBP_Battle_Kill_1026_V3");
            m.add("Panel", "Actor", None, [vec![0x00, 0x05], life.to_le_bytes().to_vec(), [tint, 0.5, 0.25, 1.0].map(f32::to_le_bytes).concat(), vec![0; 4]].concat());
            m.write()
        };
        let done = finish("UI/WBP_Battle_Kill_1026_V3.uasset", "BlueprintGeneratedClass", &tinted(7, 0.75), Told::Same, Some(&tinted(1, 0.1)), true, &now, &filter);
        let Ok(Finish::Carried { bytes, written: true, changed, notes }) = done else { panic!("{done:?}") };
        assert!(changed == ["Panel - TintColor"] && notes.is_empty());
        assert_eq!(bytes, tinted(1, 0.75));
        let colors = crate::xtra_update_carry::colors(&Pkg::read(&bytes).unwrap(), &now, &filter).unwrap();
        assert_eq!(colors.iter().map(|c| c.rgba).collect::<Vec<_>>(), [[0.75, 0.5, 0.25, 1.0]]);
    }

    #[test]
    fn a_blueprint_whose_colors_have_no_place_in_the_games_goes_on_as_the_mods_own() {
        let mut m = Made::new("/Game/A");
        m.add("A", "Actor", None, [vec![0x00, 0x05, 7, 0, 0, 0], vec![0; 20]].concat());
        let tinted = m.write();
        let Ok(Finish::Carried { bytes, written: false, changed, notes }) = ask("B/BP_X.uasset", "BlueprintGeneratedClass", Told::Moved(tinted.clone(), Some(1)), true, false) else { panic!() };
        assert!(bytes == tinted && changed.is_empty() && notes == ["A - TintColor is no longer in the game's file"]);
    }
}
