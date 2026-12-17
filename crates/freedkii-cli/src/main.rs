//! `freedkii` — asset tools and the playable game front ends.
//!
//! The terminal game needs nothing but a Rust toolchain and works over SSH; the
//! optional `gui` command opens a native window through `freedkii-gui`.

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use freedkii_audio::Cue;
use freedkii_core::{
    CreatureKind, Difficulty, DoorKind, GameEvent, HeroKind, Outcome, RoomKind, Spell, Tile,
    TrapKind, World, CAMPAIGN_LEVELS, NEUTRAL_PLAYER,
};
use freedkii_kwd::{Table, NON_TABLE, TABLES};
use freedkii_wad::{AssetKind, Wad};

/// Archives that make up an install.
const ARCHIVES: [&str; 5] = [
    "Paths.WAD",
    "Sprite.WAD",
    "Frontend.WAD",
    "Meshes.WAD",
    "EngineTextures.WAD",
];

const USAGE: &str = "\
usage:
  freedkii play [--seed N] [--level N] [--map NAME]
                [--difficulty easy|normal|hard] [--script FILE] [--plain]
                [--tiles] [--sound] [--maps DIR]
                                            play the campaign or one map (interactive or scripted)
  freedkii gui [--seed N] [--level N | --map NAME] [--difficulty D] [--mute]
               [--no-movies] [--shot FILE] [--menu] [--maps DIR]
                                            open the native window (no level: main menu)
  freedkii render <out.png> [--seed N] [--level N] [--difficulty D] [--maps DIR]
                                            write a picture of a new dungeon

  --maps DIR is the install's Data/editor/maps directory. It is found
  automatically when the game data sits beside the binary or above it;
  with it, levels are the original .kld maps instead of generated ones.
  --map NAME plays one shipped map instead of a campaign realm: the Setup
  screen's skirmish maps (Alcatraz, King Of The Hill, ...) and the secret
  levels. `freedkii maps` lists them.
  freedkii maps [--maps DIR]                list every shipped map by name
  freedkii hiscores [--maps DIR]            list the install's high-score table
  freedkii sound <out-dir>                  write every sound cue as a WAV
  freedkii inspect <data-dir>               summarise every DWFB archive
  freedkii wad list <archive>               list entries with sizes and kinds
  freedkii wad extract <archive> <out-dir>  extract every entry
  freedkii wad sprites <archive> <out-dir>  decode every PSFB sheet to PNG frames
  freedkii wad paths <archive>             list the KCS camera paths and their keyframes
  freedkii tables <editor-dir> [--all] [--creatures] [--traps]
                                            list the game's .kwd rule tables
";

const HELP: &str = "\
commands:
  dig X Y                    send imps to dig or mine a tile
  build ROOM X Y [W H]       build a room; W and H default to 1
  sell X Y                   sell one room tile, trap or door (half back)
  trap KIND X Y              place a trap (needs a workshop)
  door KIND X Y              place a door (needs a workshop)
  summon KIND                summon a creature at the heart
  cast SPELL [X Y]           cast a Keeper spell; heal, the strikes, creategold,
                             calltoarms, tremor and inferno name the tile they act on
  wait [N]                   advance N ticks (default 1)
  map / status               redraw the map / show the status line
  rooms / creatures          list your rooms and your creatures
  save FILE / load FILE      write or read a save
  shot FILE                  write a PNG picture of the dungeon
  next                       descend, after winning a level
  restart                    restart the current level
  help / quit

rooms:
  treasury 40/tile    lair 30       training 60    hatchery 50
  library 70          guard 60      workshop 80    casino 80
  temple 100          prison 70     combatpit 80   graveyard 90
  torture 80

creatures (mana): imp 20, goblin 35, skeleton 40, warlock 60, darkelf 55,
  mistress 85, troll 90, salamander 95, vampire 110, biledemon 130,
  blackknight 160, darkangel 185, horny 300

spells (mana): sightofevil 10, calltoarms 25, thunderbolt 35, heal 30,
  chicken 40, oneshotreaper 55, tremor 45, creategold 60, inferno 90,
  turncoat 120, summonhorny 300

traps: spike, lightning, gas, fireburst, boulder, alarm, sentry, freeze,
  fear, trigger, guardpost
doors: wooden, steel, magic
";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("freedkii: {message}");
            eprintln!();
            eprint!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}\n{HELP}");
        return Ok(());
    }

    match args.first().map(String::as_str) {
        Some("play") => play(&args[1..]),
        Some("gui") => gui(&args[1..]),
        Some("maps") => maps_command(&args[1..]),
        Some("render") => render_command(&args[1..]),
        Some("hiscores") => hiscores_command(&args[1..]),
        Some("sound") => sound_command(
            args.get(1).ok_or("sound needs an output directory")?,
            args.iter().any(|arg| arg == "--play"),
        ),
        Some("inspect") => inspect(Path::new(
            args.get(1).ok_or("inspect needs a data directory")?,
        )),
        Some("tables") => tables(
            Path::new(
                args.get(1)
                    .ok_or("tables needs the Data/editor directory")?,
            ),
            args.iter().any(|arg| arg == "--all"),
            args.iter().any(|arg| arg == "--creatures"),
            args.iter().any(|arg| arg == "--traps"),
        ),
        Some("wad") => match args.get(1).map(String::as_str) {
            Some("list") => wad_list(Path::new(args.get(2).ok_or("wad list needs a file")?)),
            Some("extract") => wad_extract(
                Path::new(args.get(2).ok_or("wad extract needs a file")?),
                Path::new(args.get(3).ok_or("wad extract needs an output directory")?),
            ),
            Some("sprites") => wad_sprites(
                Path::new(args.get(2).ok_or("wad sprites needs a file")?),
                Path::new(args.get(3).ok_or("wad sprites needs an output directory")?),
            ),
            Some("paths") => wad_paths(Path::new(args.get(2).ok_or("wad paths needs a file")?)),
            _ => Err("wad needs a subcommand: list, extract, sprites or paths".to_string()),
        },
        _ => Err("no command given".to_string()),
    }
}

// ---------------------------------------------------------------------------
// Game
// ---------------------------------------------------------------------------

/// Presentation options for one session.
#[derive(Clone, Copy, Debug, Default)]
struct Options {
    plain: bool,
    tiles: bool,
    sound: bool,
}

impl Options {
    fn draw(&self, world: &World) -> String {
        if self.tiles && !self.plain {
            render_tiles(world)
        } else {
            render(world, self.plain)
        }
    }
}

fn parse_level(text: &str) -> Result<u32, String> {
    let asked: u32 = text
        .parse()
        .map_err(|_| "--level needs an integer".to_string())?;
    if asked == 0 || asked > CAMPAIGN_LEVELS {
        return Err(format!(
            "--level is 1 to {CAMPAIGN_LEVELS} (level 1 is the first)"
        ));
    }
    Ok(asked - 1)
}

fn parse_difficulty(text: &str) -> Result<Difficulty, String> {
    Difficulty::parse(text).ok_or_else(|| format!("unknown difficulty '{text}'"))
}

/// Build a world from the retail level data when it can be found, and from
/// the deterministic generator otherwise.
///
/// An explicit `--maps` directory is authoritative: a missing or unreadable
/// map there is an error, not a silent fall back to a generated level.
fn world_for(
    seed: u64,
    level: u32,
    difficulty: Difficulty,
    maps: Option<&Path>,
) -> Result<World, String> {
    let explicit = maps.is_some();
    let Some(dir) = maps
        .map(Path::to_path_buf)
        .or_else(freedkii_level::autodetect)
    else {
        return Ok(World::start_with(seed, level, difficulty));
    };

    let loaded = freedkii_level::load(&dir, level).and_then(|loaded| {
        loaded
            .to_world(level, seed, difficulty)
            .map(|world| (loaded, world))
    });
    match loaded {
        Ok((loaded, world)) => {
            println!(
                "Using the original level map {} ({}).",
                loaded.path.display(),
                loaded.map.summary()
            );
            Ok(world)
        }
        Err(message) => {
            if explicit {
                Err(message)
            } else {
                Ok(World::start_with(seed, level, difficulty))
            }
        }
    }
}

/// Build a single-map game from a named shipped map.
///
/// Unlike [`world_for`], a missing or unreadable map is always an error:
/// the player named it.
fn world_for_map(
    seed: u64,
    difficulty: Difficulty,
    name: &str,
    maps: Option<&Path>,
) -> Result<World, String> {
    let dir = maps
        .map(Path::to_path_buf)
        .or_else(freedkii_level::autodetect)
        .ok_or("no install found; pass --maps DIR")?;
    let loaded = freedkii_level::load_named(&dir, name)?;
    let world = loaded.to_map_world(seed, difficulty)?;
    println!(
        "Using the original map {} ({}).",
        loaded.path.display(),
        loaded.map.summary()
    );
    Ok(world)
}

/// `freedkii maps`: list every map the install ships.
fn maps_command(args: &[String]) -> Result<(), String> {
    let mut maps: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--maps" => {
                maps = Some(PathBuf::from(args.get(i + 1).ok_or("--maps needs a path")?));
                i += 2;
            }
            other => return Err(format!("unknown maps argument {other}")),
        }
    }
    let dir = maps
        .or_else(freedkii_level::autodetect)
        .ok_or("no install found; pass --maps DIR")?;
    let names = freedkii_level::map_names(&dir);
    if names.is_empty() {
        return Err(format!("{} holds no maps", dir.display()));
    }
    for name in names {
        if name.to_ascii_lowercase().starts_with("level") {
            println!("{name} (campaign)");
            continue;
        }
        // Skirmish maps are won by razing the rival Keeper hearts the map
        // stages; a map that stages none has no such win.
        match freedkii_level::load_named(&dir, &name) {
            Ok(loaded) => {
                let rivals = loaded.scenario().rivals.len();
                match rivals {
                    0 => println!("{name} (map, no rival Keeper)"),
                    1 => println!("{name} (map, 1 rival Keeper)"),
                    n => println!("{name} (map, {n} rival Keepers)"),
                }
            }
            Err(error) => println!("{name} (map, unreadable: {error})"),
        }
    }
    Ok(())
}

fn play(args: &[String]) -> Result<(), String> {
    let mut seed: u64 = 1;
    let mut level: u32 = 0;
    let mut map: Option<String> = None;
    let mut difficulty = Difficulty::Normal;
    let mut script: Option<PathBuf> = None;
    let mut maps: Option<PathBuf> = None;
    let mut options = Options::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                seed = args
                    .get(i + 1)
                    .ok_or("--seed needs a value")?
                    .parse()
                    .map_err(|_| "--seed needs an integer".to_string())?;
                i += 2;
            }
            "--level" => {
                level = parse_level(args.get(i + 1).ok_or("--level needs a value")?)?;
                i += 2;
            }
            "--map" => {
                map = Some(args.get(i + 1).ok_or("--map needs a name")?.clone());
                i += 2;
            }
            "--difficulty" => {
                difficulty =
                    parse_difficulty(args.get(i + 1).ok_or("--difficulty needs a value")?)?;
                i += 2;
            }
            "--script" => {
                script = Some(PathBuf::from(
                    args.get(i + 1).ok_or("--script needs a path")?,
                ));
                i += 2;
            }
            "--maps" => {
                maps = Some(PathBuf::from(args.get(i + 1).ok_or("--maps needs a path")?));
                i += 2;
            }
            "--plain" => {
                options.plain = true;
                i += 1;
            }
            "--tiles" => {
                options.tiles = true;
                i += 1;
            }
            "--sound" => {
                options.sound = true;
                i += 1;
            }
            other => return Err(format!("unknown play argument {other}")),
        }
    }

    let mut world = match &map {
        Some(name) => world_for_map(seed, difficulty, name, maps.as_deref())?,
        None => world_for(seed, level, difficulty, maps.as_deref())?,
    };
    match script {
        Some(path) => run_script(&mut world, &path, options, maps.as_deref()),
        None => run_interactive(&mut world, options, maps.as_deref()),
    }
}

fn gui(args: &[String]) -> Result<(), String> {
    let mut seed: u64 = 1;
    let mut level: Option<u32> = None;
    let mut map: Option<String> = None;
    let mut difficulty = Difficulty::Normal;
    let mut sound = true;
    let mut movies = true;
    let mut screenshot = None;
    let mut force_menu = false;
    let mut maps: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                seed = args
                    .get(i + 1)
                    .ok_or("--seed needs a value")?
                    .parse()
                    .map_err(|_| "--seed needs an integer".to_string())?;
                i += 2;
            }
            "--level" => {
                level = Some(parse_level(
                    args.get(i + 1).ok_or("--level needs a value")?,
                )?);
                i += 2;
            }
            "--map" => {
                map = Some(args.get(i + 1).ok_or("--map needs a name")?.clone());
                i += 2;
            }
            "--difficulty" => {
                difficulty =
                    parse_difficulty(args.get(i + 1).ok_or("--difficulty needs a value")?)?;
                i += 2;
            }
            "--mute" => {
                sound = false;
                i += 1;
            }
            "--no-movies" => {
                movies = false;
                i += 1;
            }
            "--shot" | "--screenshot" => {
                screenshot = Some(PathBuf::from(args.get(i + 1).ok_or("--shot needs a path")?));
                i += 2;
            }
            "--menu" => {
                force_menu = true;
                i += 1;
            }
            "--maps" => {
                maps = Some(PathBuf::from(args.get(i + 1).ok_or("--maps needs a path")?));
                i += 2;
            }
            other => return Err(format!("unknown gui argument {other}")),
        }
    }

    // Resolve the map here so the GUI does not have to search the disk.
    let maps = match maps {
        Some(dir) => Some(dir),
        None => freedkii_level::autodetect(),
    };

    // Without an explicit level or map the original front end comes first; a
    // screenshot always shows the level itself.
    if level.is_some() && map.is_some() {
        return Err("pass --level or --map, not both".to_string());
    }
    let menu = force_menu || (level.is_none() && map.is_none() && screenshot.is_none());
    freedkii_gui::run(freedkii_gui::GuiOptions {
        seed,
        level: level.unwrap_or(0),
        part: 0,
        map,
        difficulty,
        sound,
        movies,
        menu,
        screenshot,
        maps,
    })
}

fn run_interactive(world: &mut World, options: Options, maps: Option<&Path>) -> Result<(), String> {
    println!("{}", options.draw(world));
    println!("Type 'help' for commands, 'quit' to leave.");

    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut line = String::new();
    // The level whose result is already in the install's table, so a won realm
    // is offered once however many commands follow it.
    let mut recorded: Option<u32> = None;

    loop {
        print!("\n> ");
        io::stdout().flush().map_err(|e| e.to_string())?;
        line.clear();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }

        match execute(world, line.trim(), options, maps) {
            Ok(Action::Quit) => return Ok(()),
            Ok(Action::Handled) => {
                println!("{}", options.draw(world));
                if let Some(outcome) = world.outcome {
                    println!("{}", outcome_line(outcome));
                    println!("{}", outcome_hint(world));
                    if recorded != Some(world.level) {
                        recorded = Some(world.level);
                        if let Some(place) = record_score(world, maps) {
                            println!("Place {place} in the install's high-score table.");
                        }
                    }
                }
            }
            Err(message) => println!("! {message}"),
        }
    }
}

fn run_script(
    world: &mut World,
    path: &Path,
    options: Options,
    maps: Option<&Path>,
) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;

    for (number, raw) in text.lines().enumerate() {
        let command = raw.trim();
        if command.is_empty() || command.starts_with('#') {
            continue;
        }
        match execute(world, command, options, maps) {
            Ok(Action::Quit) => break,
            Ok(Action::Handled) => {
                if world.outcome.is_some() {
                    break;
                }
            }
            Err(message) => {
                println!("! {}:{}: {message}", path.display(), number + 1);
            }
        }
    }

    println!("{}", options.draw(world));
    match world.outcome {
        Some(outcome) => {
            println!("{}", outcome_line(outcome));
            println!("{}", outcome_hint(world));
            if let Some(place) = record_score(world, maps) {
                println!("Place {place} in the install's high-score table.");
            }
        }
        None => println!("script finished without an outcome at tick {}", world.tick),
    }
    Ok(())
}

/// Offer a won realm to the install's own `Data/Settings/HiScores.dat`.
///
/// The name is the one the campaign's `Players.kld` gives the human Keeper,
/// and the code is the map the realm was played on, so a row is written the way
/// the original writes it. Returns the place the score took.
fn record_score(world: &World, maps: Option<&Path>) -> Option<usize> {
    if world.outcome != Some(Outcome::Victory) {
        return None;
    }
    let dir = maps
        .map(Path::to_path_buf)
        .or_else(freedkii_level::autodetect)?;
    let code = world
        .level_code
        .clone()
        .unwrap_or_else(|| (world.level + 1).to_string());
    freedkii_level::record_score(&dir, world.score, "Player", &code)
}

/// Print the install's high-score table.
fn hiscores_command(args: &[String]) -> Result<(), String> {
    let mut maps: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--maps" => {
                maps = Some(PathBuf::from(args.get(i + 1).ok_or("--maps needs a path")?));
                i += 2;
            }
            other => return Err(format!("unknown hiscores argument {other}")),
        }
    }
    let dir = maps
        .or_else(freedkii_level::autodetect)
        .ok_or("no install found; pass --maps DIR")?;
    let shipped = freedkii_level::hiscores_path(&dir)
        .ok_or_else(|| format!("no Settings/HiScores.dat beside {}", dir.display()))?;
    // A won realm is written to the port's own table, so that is the one to
    // show when it exists; the install's file is only ever read.
    let path = freedkii_level::user_hiscores_path()
        .filter(|ours| ours.is_file())
        .unwrap_or(shipped);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let rows = freedkii_core::hiscores::parse(&bytes);
    println!("{}", path.display());
    for (index, row) in rows.iter().enumerate() {
        if row.name.is_empty() {
            continue;
        }
        println!(
            "{:>2}. {:>9}  {:<31} {}",
            index + 1,
            row.score,
            row.name,
            row.level
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Handled,
    Quit,
}

fn execute(
    world: &mut World,
    input: &str,
    options: Options,
    maps: Option<&Path>,
) -> Result<Action, String> {
    if input.is_empty() {
        return Ok(Action::Handled);
    }
    let parts: Vec<&str> = input.split_whitespace().collect();

    let result = match parts[0].to_ascii_lowercase().as_str() {
        "help" | "?" => {
            print!("{HELP}");
            Ok(Action::Handled)
        }
        "quit" | "exit" | "q" => Ok(Action::Quit),
        "status" => {
            println!("{}", world.status());
            Ok(Action::Handled)
        }
        "map" => {
            println!("{}", options.draw(world));
            Ok(Action::Handled)
        }
        "shot" | "screenshot" => {
            let path = parts.get(1).ok_or("usage: shot <file.png>")?;
            fs::write(path, freedkii_render::render_png(world))
                .map_err(|e| format!("{path}: {e}"))?;
            println!(
                "Wrote {path} ({}x{} pixels).",
                freedkii_render::WIDTH,
                freedkii_render::HEIGHT
            );
            Ok(Action::Handled)
        }
        "dig" => {
            let (x, y) = coordinates(&parts, 1)?;
            world.dig(x, y)?;
            Ok(Action::Handled)
        }
        "build" | "room" => {
            let room = parts.get(1).ok_or("usage: build <room> X Y [W H]")?;
            let room = RoomKind::parse(room).ok_or_else(|| {
                format!("unknown room '{room}'; try treasury, lair, hatchery, library, ...")
            })?;
            let (x, y) = coordinates(&parts, 2)?;
            let w = optional_number(&parts, 4)?.unwrap_or(1);
            let h = optional_number(&parts, 5)?.unwrap_or(1);
            world.build(x, y, w, h, room)?;
            Ok(Action::Handled)
        }
        "sell" => {
            let (x, y) = coordinates(&parts, 1)?;
            world.sell(x, y)?;
            Ok(Action::Handled)
        }
        "trap" => {
            let kind = parts.get(1).ok_or("usage: trap <kind> X Y")?;
            let kind = TrapKind::parse(kind).ok_or_else(|| format!("unknown trap '{kind}'"))?;
            let (x, y) = coordinates(&parts, 2)?;
            world.place_trap(x, y, kind)?;
            Ok(Action::Handled)
        }
        "door" => {
            let kind = parts.get(1).ok_or("usage: door <kind> X Y")?;
            let kind = DoorKind::parse(kind).ok_or_else(|| format!("unknown door '{kind}'"))?;
            let (x, y) = coordinates(&parts, 2)?;
            world.place_door(x, y, kind)?;
            Ok(Action::Handled)
        }
        "summon" => {
            let name = parts.get(1).ok_or("usage: summon <creature>")?;
            let kind = CreatureKind::parse(name)
                .ok_or_else(|| format!("unknown creature '{name}'; type 'help'"))?;
            world.summon(kind)?;
            Ok(Action::Handled)
        }
        "cast" => {
            let name = parts.get(1).ok_or("usage: cast <spell> [X Y]")?;
            // A spell the original aims at a thing names its tile: the hero to
            // strike, the creature to heal, or the floor to drop gold on.
            let target = match (parts.get(2), parts.get(3)) {
                (Some(x), Some(y)) => Some((
                    x.parse::<i32>()
                        .map_err(|_| "X must be a number".to_string())?,
                    y.parse::<i32>()
                        .map_err(|_| "Y must be a number".to_string())?,
                )),
                (None, None) => None,
                _ => return Err("cast needs both X and Y, or neither".to_string()),
            };
            if let Some(spell) = Spell::parse(name) {
                match target {
                    Some(at) => world.cast_at(spell, at)?,
                    None => world.cast(spell)?,
                }
            } else if name.eq_ignore_ascii_case("create_imp")
                || name.eq_ignore_ascii_case("createimp")
            {
                // `create_imp` is the shipped spell name for an imp.
                if target.is_some() {
                    return Err("a summon takes no tile".to_string());
                }
                world.summon(CreatureKind::Imp)?;
            } else {
                let stripped = name
                    .trim_start_matches("summon_")
                    .trim_start_matches("summon");
                match CreatureKind::parse(stripped) {
                    Some(kind) => {
                        if target.is_some() {
                            return Err("a summon takes no tile".to_string());
                        }
                        world.summon(kind)?;
                    }
                    None => return Err(format!("unknown spell '{name}'; type 'help'")),
                }
            }
            Ok(Action::Handled)
        }
        "wait" | "tick" => {
            let ticks: u64 = match parts.get(1) {
                Some(text) => text
                    .parse()
                    .map_err(|_| "wait needs a whole number of ticks".to_string())?,
                None => 1,
            };
            for _ in 0..ticks.min(50_000) {
                world.step();
                if world.outcome.is_some() {
                    break;
                }
            }
            Ok(Action::Handled)
        }
        "rooms" => {
            print_rooms(world);
            Ok(Action::Handled)
        }
        "creatures" | "army" => {
            print_creatures(world);
            Ok(Action::Handled)
        }
        "save" => {
            let path = parts.get(1).ok_or("usage: save <file>")?;
            fs::write(path, world.save_text()).map_err(|e| format!("{path}: {e}"))?;
            println!("Saved to {path}.");
            Ok(Action::Handled)
        }
        "load" => {
            let path = parts.get(1).ok_or("usage: load <file>")?;
            let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            let mut loaded = World::load_text(&text)?;
            // The save carries the script's flags and timers, not its nodes.
            // A single-map save names its map; a campaign save names its
            // level, which the parts rule turns back into a map file.
            let level = loaded.level;
            let map = loaded.map_name.clone();
            let source = maps.map(|dir| match &map {
                Some(name) => freedkii_level::load_named(dir, name),
                None => freedkii_level::load(dir, level),
            });
            if let Some(script) = source.and_then(Result::ok).and_then(|level| level.script()) {
                loaded.reattach_script(script);
            }
            *world = loaded;
            println!("Loaded {path}.");
            Ok(Action::Handled)
        }
        "next" => {
            if world.is_skirmish() {
                return Err("this map has no next realm".to_string());
            }
            if world.campaign_complete {
                println!("The campaign is complete. Nothing left to conquer.");
                return Ok(Action::Handled);
            }
            if world.outcome != Some(Outcome::Victory) {
                return Err("you must win this level first".to_string());
            }
            if world.level + 1 >= CAMPAIGN_LEVELS {
                return Err("the campaign is complete".to_string());
            }
            let level = world.level + 1;
            let retail = maps
                .and_then(|dir| freedkii_level::load(dir, level).ok())
                .and_then(|loaded| loaded.to_world(level, world.seed, world.difficulty).ok());
            let next = match retail {
                Some(next) => world.carry_into(next),
                None => world.next_level()?,
            };
            *world = next;
            println!(
                "Descending to level {}: {}",
                world.level + 1,
                world.level_name()
            );
            Ok(Action::Handled)
        }
        "restart" => {
            let (seed, level, difficulty) = (world.seed, world.level, world.difficulty);
            let map = world.map_name.clone();
            *world = match map {
                Some(name) => world_for_map(seed, difficulty, &name, maps)?,
                None => maps
                    .and_then(|dir| freedkii_level::load(dir, level).ok())
                    .and_then(|loaded| loaded.to_world(level, seed, difficulty).ok())
                    .unwrap_or_else(|| World::start_with(seed, level, difficulty)),
            };
            println!("{} restarted.", world.level_name());
            Ok(Action::Handled)
        }
        other => Err(format!("unknown command '{other}'; type 'help'")),
    };
    play_events(world, options.sound);
    result
}

fn play_events(world: &mut World, sound: bool) {
    let events = std::mem::take(&mut world.events);
    let speeches = std::mem::take(&mut world.script_state.speeches);
    if !sound {
        return;
    }
    if let Some(id) = speeches.last() {
        if let Some(bank) = world
            .script
            .as_ref()
            .and_then(|script| script.speech_bank.as_deref())
        {
            let _ = freedkii_audio::play_speech(bank, *id as usize);
        }
    }
    let mut played: Vec<Cue> = Vec::new();
    for event in events {
        let cue = match event {
            GameEvent::Dig => Cue::Dig,
            GameEvent::Mined => Cue::Mined,
            GameEvent::Build => Cue::Build,
            GameEvent::Summon => Cue::Summon,
            GameEvent::Cast => Cue::Cast,
            GameEvent::HeroFell => Cue::HeroFell,
            GameEvent::Trap => Cue::Trap,
            GameEvent::Victory => Cue::Victory,
            GameEvent::Defeat => Cue::Defeat,
        };
        if !played.contains(&cue) && freedkii_audio::play(cue) {
            played.push(cue);
        }
    }
}

fn coordinates(parts: &[&str], from: usize) -> Result<(i32, i32), String> {
    let x = parts
        .get(from)
        .ok_or("need an X coordinate")?
        .parse::<i32>()
        .map_err(|_| "X must be a number".to_string())?;
    let y = parts
        .get(from + 1)
        .ok_or("need a Y coordinate")?
        .parse::<i32>()
        .map_err(|_| "Y must be a number".to_string())?;
    Ok((x, y))
}

fn optional_number(parts: &[&str], at: usize) -> Result<Option<i32>, String> {
    match parts.get(at) {
        Some(text) => text
            .parse()
            .map(Some)
            .map_err(|_| "W and H must be numbers".to_string()),
        None => Ok(None),
    }
}

fn outcome_line(outcome: Outcome) -> String {
    match outcome {
        Outcome::Victory => "=== VICTORY ===".to_string(),
        Outcome::Defeat => "=== DEFEAT ===".to_string(),
    }
}

fn outcome_hint(world: &World) -> String {
    match world.outcome {
        Some(Outcome::Victory) if world.campaign_complete => format!(
            "The whole campaign is won. {}. Type 'restart' to play this level again.",
            world.score_summary()
        ),
        Some(Outcome::Victory) => format!(
            "Type 'next' to descend to the next level, or 'quit'.  {}",
            world.score_summary()
        ),
        Some(Outcome::Defeat) => format!(
            "{} Type 'restart' to try this level again.  {}",
            if world.heart_hp > 0 {
                "The realm is lost."
            } else {
                "The heart is lost."
            },
            world.score_summary()
        ),
        None => String::new(),
    }
}

fn paint(plain: bool, code: &str, glyph: char) -> String {
    if plain {
        glyph.to_string()
    } else {
        format!("\x1b[{code}m{glyph}\x1b[0m")
    }
}

fn tile_colour(tile: Tile) -> &'static str {
    match tile {
        Tile::Rock => "90",
        Tile::Gold | Tile::Gems => "1;33",
        Tile::Dirt => "33",
        Tile::Water => "1;34",
        Tile::Lava => "1;31",
        Tile::WoodenBridge => "33",
        Tile::StoneBridge => "1;37",
        Tile::Floor => "90",
        Tile::Door => "1;33",
        Tile::Heart => "1;31",
        Tile::HeroGate => "1;35",
        Tile::Portal => "1;35",
        Tile::ClaimedPortal => "1;36",
        Tile::ManaVault => "1;34",
        Tile::Treasury => "1;33",
        Tile::Lair => "32",
        Tile::TrainingRoom => "1;36",
        Tile::Hatchery => "32",
        Tile::Library => "34",
        Tile::GuardRoom => "35",
        Tile::Workshop => "36",
        Tile::Casino => "1;33",
        Tile::Temple => "1;37",
        Tile::Prison => "90",
        Tile::CombatPit => "31",
        Tile::Graveyard => "90",
        Tile::TortureChamber => "35",
    }
}

fn creature_colour(kind: CreatureKind) -> &'static str {
    match kind {
        CreatureKind::Imp => "36",
        CreatureKind::Goblin | CreatureKind::BileDemon => "32",
        CreatureKind::Skeleton => "37",
        CreatureKind::Warlock | CreatureKind::DarkElf => "34",
        CreatureKind::Mistress | CreatureKind::DarkAngel => "35",
        CreatureKind::Troll | CreatureKind::Salamander => "1;32",
        CreatureKind::Vampire => "1;31",
        CreatureKind::BlackKnight => "1;37",
        CreatureKind::Horny => "1;31",
    }
}

fn render(world: &World, plain: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "FreeDKII - {}  [{}]  score {}\n",
        world.title(),
        world.difficulty.name(),
        world.score
    ));
    out.push_str(&world.status());
    out.push_str(&format!("\nobjective: {}\n", world.objective()));

    for y in 0..world.grid.height() {
        for x in 0..world.grid.width() {
            let at = (x, y);

            if let Some(hero) = world.heroes.iter().find(|hero| hero.at == at) {
                let code = if hero.kind == HeroKind::Chicken {
                    "1;93"
                } else {
                    "1;91"
                };
                out.push_str(&paint(plain, code, hero.kind.glyph()));
                continue;
            }
            if let Some(creature) = world.creatures.iter().find(|creature| creature.at == at) {
                // A rival Keeper's creatures are upper case and red.
                if creature.is_rival(world.keeper_id()) {
                    out.push_str(&paint(
                        plain,
                        "1;91",
                        creature.kind.glyph().to_ascii_uppercase(),
                    ));
                } else {
                    out.push_str(&paint(
                        plain,
                        creature_colour(creature.kind),
                        creature.kind.glyph(),
                    ));
                }
                continue;
            }
            if world.gold_piles.iter().any(|pile| pile.at == at) {
                out.push_str(&paint(plain, "1;33", '$'));
                continue;
            }
            if world.crates.iter().any(|loose| loose.at == at) {
                out.push_str(&paint(plain, "1;33", '&'));
                continue;
            }
            if world.traps.iter().any(|trap| trap.at == at) {
                out.push_str(&paint(plain, "1;31", '!'));
                continue;
            }

            match world.grid.get(x, y) {
                Some(tile) => out.push_str(&paint(plain, tile_colour(tile), tile.glyph())),
                None => out.push(' '),
            }
        }
        out.push('\n');
    }

    out.push_str(
        "legend: i imp  g goblin  s skeleton  w warlock  e dark elf  m mistress  t troll\n",
    );
    out.push_str(
        "        a salamander  v vampire  b bile demon  k black knight  n dark angel  Z Horny\n",
    );
    out.push_str("        W hero  c chicken  ! trap  H heart  G gate  $ gold  & crate  * gems\n");
    out.push_str("rooms:  T treasury  L lair  X training  F hatchery  Y library  D guard\n");
    out.push_str(
        "        K workshop  C casino  M temple  P prison  V combat pit  A graveyard  Q torture\n",
    );

    let tail = world.log.len().saturating_sub(5);
    for line in &world.log[tail..] {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Truecolour tile view: every map cell is a solid colour block with its
/// terrain or occupant drawn on top. Works in any ANSI 24-bit terminal.
fn render_tiles(world: &World) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "FreeDKII - {}  [{}]  score {}\n",
        world.title(),
        world.difficulty.name(),
        world.score
    ));
    out.push_str(&world.status());
    out.push_str("\n\n");

    for y in 0..world.grid.height() {
        for x in 0..world.grid.width() {
            let at = (x, y);
            let tile = world.grid.get(x, y).unwrap_or(Tile::Rock);
            let (glyph, fg) = if let Some(hero) = world.heroes.iter().find(|hero| hero.at == at) {
                (hero.kind.glyph(), [255, 244, 226])
            } else if let Some(creature) = world.creatures.iter().find(|creature| creature.at == at)
            {
                let colour = freedkii_render::creature_colour(creature.kind);
                (creature.kind.glyph(), [colour[0], colour[1], colour[2]])
            } else if world.gold_piles.iter().any(|pile| pile.at == at) {
                ('$', [255, 214, 96])
            } else if world.crates.iter().any(|loose| loose.at == at) {
                ('&', [188, 136, 72])
            } else if world.traps.iter().any(|trap| trap.at == at) {
                ('!', [255, 116, 108])
            } else if world.doors.iter().any(|door| door.at == at) {
                ('+', [214, 182, 124])
            } else if tile == Tile::Rock {
                (' ', [120, 120, 130])
            } else {
                (tile.glyph(), [238, 230, 212])
            };
            let bg = freedkii_render::tile_colour(tile);
            out.push_str(&format!(
                "\x1b[48;2;{};{};{}m\x1b[38;2;{};{};{}m{glyph} \x1b[0m",
                bg[0], bg[1], bg[2], fg[0], fg[1], fg[2]
            ));
        }
        out.push('\n');
    }

    out.push_str("\ntiles: solid colour is terrain; letters are rooms and units\n");
    let tail = world.log.len().saturating_sub(4);
    for line in &world.log[tail..] {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn print_rooms(world: &World) {
    println!("Your rooms:");
    let built = world.built_rooms();
    if built.is_empty() {
        println!("  (none yet - open floor is free, rooms are built)");
    }
    for (room, count) in built {
        println!(
            "  {:<16} {:>3} tiles   {}",
            room.name(),
            count,
            room.effect()
        );
    }
    println!();
    println!("Rooms you can build (cost per tile):");
    for room in RoomKind::ALL {
        if !world.room_available(room) {
            continue;
        }
        println!(
            "  {:<16} {:>3}   {}",
            room.name(),
            room.cost(),
            room.effect()
        );
    }
    let withheld: Vec<&str> = RoomKind::ALL
        .iter()
        .filter(|room| !world.room_available(**room))
        .map(|room| room.name())
        .collect();
    if !withheld.is_empty() {
        println!();
        println!("Not offered in this realm: {}", withheld.join(", "));
    }
    println!();
    println!("Traps need a workshop; then: trap <kind> X Y");
    for trap in TrapKind::ALL {
        println!(
            "  {:<16} {:>3} gold, {}s recharge",
            trap.name(),
            trap.cost(),
            trap.recharge_seconds()
        );
    }
    println!("Doors need a workshop; then: door <kind> X Y");
    for door in DoorKind::ALL {
        println!(
            "  {:<16} {:>3} gold, {} hit points",
            door.name(),
            door.cost(),
            door.hp()
        );
    }
}

fn print_creatures(world: &World) {
    let keeper = world.keeper_id();
    let mine: Vec<_> = world
        .creatures
        .iter()
        .filter(|creature| !creature.is_rival(keeper))
        .collect();
    let allowance = world.portal_allowance();
    println!(
        "Your creatures ({}{}), food capacity {}:",
        mine.len(),
        if allowance > 0 {
            format!("/{allowance} your portals support")
        } else {
            String::new()
        },
        2 + world.room_count(RoomKind::Hatchery) * 2
    );
    for creature in mine {
        println!(
            "  #{:<3} {:<13} level {:>2}  hp {:>3}/{:<3}  xp {:>4}  kills {:>2}  at ({}, {})",
            creature.id,
            creature.kind.name(),
            creature.level(),
            creature.hp,
            creature.max_hp(),
            creature.xp,
            creature.kills,
            creature.at.0,
            creature.at.1
        );
    }
    if !world.rivals.is_empty() {
        println!("Rival Keepers:");
        for rival in &world.rivals {
            println!(
                "  {} ({})  heart {}/{} at ({}, {}){}",
                rival.name,
                if rival.alive() { "alive" } else { "razed" },
                rival.heart_hp,
                rival.heart_max,
                rival.heart_at.0,
                rival.heart_at.1,
                if rival.alive() { "" } else { ", its army is dead" }
            );
            for creature in world
                .creatures
                .iter()
                .filter(|creature| creature.owner == rival.id)
            {
                println!(
                    "    {:<13} level {:>2}  hp {:>3}/{:<3}  at ({}, {})",
                    creature.kind.name(),
                    creature.level(),
                    creature.hp,
                    creature.max_hp(),
                    creature.at.0,
                    creature.at.1
                );
            }
        }
    }
    if world
        .creatures
        .iter()
        .any(|creature| creature.owner == NEUTRAL_PLAYER)
    {
        println!("Wild creatures (hostile to everyone):");
        for creature in world
            .creatures
            .iter()
            .filter(|creature| creature.owner == NEUTRAL_PLAYER)
        {
            println!(
                "  {:<13} level {:>2}  hp {:>3}/{:<3}  at ({}, {})",
                creature.kind.name(),
                creature.level(),
                creature.hp,
                creature.max_hp(),
                creature.at.0,
                creature.at.1
            );
        }
    }
    if !world.prisoners.is_empty() {
        println!("Prisoners:");
        for prisoner in &world.prisoners {
            println!(
                "  {:<13} at ({}, {})  conversion {}/3",
                prisoner.kind.name(),
                prisoner.at.0,
                prisoner.at.1,
                prisoner.progress
            );
        }
    }
    println!();
    println!(
        "Summon with: summon <creature>   (research {})",
        world.research
    );
    for kind in CreatureKind::ALL {
        let room = kind
            .required_room()
            .map(|room| format!("  needs {}", room.name()))
            .unwrap_or_default();
        println!(
            "  {:<13} {:>6} mana  {:>3} research{}",
            kind.name(),
            kind.mana_cost(),
            kind.research_tier(),
            room
        );
    }
}

// ---------------------------------------------------------------------------
// Headless render and sound bank
// ---------------------------------------------------------------------------

fn render_command(args: &[String]) -> Result<(), String> {
    let out = args.first().ok_or("render needs an output PNG path")?;
    let mut seed: u64 = 1;
    let mut level: u32 = 0;
    let mut difficulty = Difficulty::Normal;
    let mut maps: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                seed = args
                    .get(i + 1)
                    .ok_or("--seed needs a value")?
                    .parse()
                    .map_err(|_| "--seed needs an integer".to_string())?;
                i += 2;
            }
            "--level" => {
                level = parse_level(args.get(i + 1).ok_or("--level needs a value")?)?;
                i += 2;
            }
            "--difficulty" => {
                difficulty =
                    parse_difficulty(args.get(i + 1).ok_or("--difficulty needs a value")?)?;
                i += 2;
            }
            "--maps" => {
                maps = Some(PathBuf::from(args.get(i + 1).ok_or("--maps needs a path")?));
                i += 2;
            }
            other => return Err(format!("unknown render argument {other}")),
        }
    }

    let world = world_for(seed, level, difficulty, maps.as_deref())?;
    fs::write(out, freedkii_render::render_png(&world)).map_err(|e| format!("{out}: {e}"))?;
    println!(
        "Wrote {out} ({}x{} pixels, level {}).",
        freedkii_render::WIDTH,
        freedkii_render::HEIGHT,
        world.level + 1
    );
    Ok(())
}

fn sound_command(dir: &str, play: bool) -> Result<(), String> {
    let files = freedkii_audio::write_bank(Path::new(dir)).map_err(|e| format!("{dir}: {e}"))?;
    println!("Wrote {} WAV cues to {dir}.", files.len());
    for track in [freedkii_audio::Track::Menu, freedkii_audio::Track::Dungeon] {
        let path = Path::new(dir).join(format!("music-{}.wav", track.name()));
        fs::write(&path, track.wav()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    println!("Wrote the two music loops to {dir}.");
    if play {
        hear_check(Path::new(dir))?;
    }
    Ok(())
}

/// Walk the written bank one file at a time and print what to listen for.
///
/// The port mixes by measurement, not by ear: nothing here can tell whether a
/// cue sounds like the game. This is the step that puts the files in front of
/// a person, one at a time, with the shipped bank and entry each cue stands in
/// for, and leaves a checklist behind for the notes.
fn hear_check(dir: &Path) -> Result<(), String> {
    let mut notes = String::from(
        "# Hear check\n\nOne line per file. Tick a box when the sound is right; \
         write what is wrong beside it. The port cannot judge this itself.\n\n",
    );
    let mut played = 0usize;

    for cue in freedkii_audio::Cue::ALL {
        let path = dir.join(format!("{}.wav", cue.name()));
        let source = cue
            .source()
            .map(|(bank, entry)| format!("{bank} {entry}"))
            .unwrap_or_else(|| "synthesised".to_string());
        println!(
            "[ ] {:<9} {:>4} ms  stands in for {source}",
            cue.name(),
            cue.length_ms()
        );
        notes.push_str(&format!(
            "- [ ] `{}` ({} ms) — stands in for {source}\n",
            cue.name(),
            cue.length_ms()
        ));
        if let Some(mut playback) = freedkii_audio::play_wave(&path) {
            playback.wait();
            played += 1;
        }
    }

    for track in [freedkii_audio::Track::Menu, freedkii_audio::Track::Dungeon] {
        let path = dir.join(format!("music-{}.wav", track.name()));
        println!("[ ] music-{:<9} loops; the cue mix must sit on top of it", track.name());
        notes.push_str(&format!(
            "- [ ] `music-{}` — the loop must not drown the cues\n",
            track.name()
        ));
        if let Some(mut playback) = freedkii_audio::play_wave(&path) {
            playback.wait();
            played += 1;
        }
    }

    let notes_path = dir.join("hear-check.md");
    fs::write(&notes_path, notes).map_err(|e| format!("{}: {e}", notes_path.display()))?;
    if played == 0 {
        println!(
            "No audio player found (tried {}); the files are in {} for another player.",
            "paplay, pw-play, aplay, ffplay, afplay, play",
            dir.display()
        );
    }
    println!("Checklist written to {}.", notes_path.display());
    Ok(())
}

// ---------------------------------------------------------------------------
// Asset tools
// ---------------------------------------------------------------------------

fn read_archive(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn inspect(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }

    let (mut found, mut total_entries, mut total_bytes) = (0usize, 0usize, 0u64);

    for name in ARCHIVES {
        let path = dir.join(name);
        if !path.is_file() {
            println!("{name:<20} missing");
            continue;
        }
        found += 1;

        let bytes = read_archive(&path)?;
        let archive = Wad::parse(&bytes).map_err(|e| format!("{name}: {e}"))?;
        let violations = archive.validate();

        let (mut png, mut sprite, mut mesh, mut camera, mut text, mut other) = (0, 0, 0, 0, 0, 0);
        let mut payload_bytes = 0u64;

        for index in 0..archive.entries().len() {
            if let Ok(data) = archive.data(index) {
                payload_bytes += data.len() as u64;
                let entry_name = archive.name(index).unwrap_or("");
                match AssetKind::of_entry(entry_name, data) {
                    AssetKind::Png => png += 1,
                    AssetKind::SpriteSheet => sprite += 1,
                    AssetKind::Mesh => mesh += 1,
                    AssetKind::CameraPath => camera += 1,
                    AssetKind::Text => text += 1,
                    AssetKind::Unknown => other += 1,
                }
            }
        }

        total_entries += archive.entries().len();
        total_bytes += payload_bytes;

        println!(
            "{name:<20} v{}  {:>5} entries  {:>9} bytes  png {}  spr {}  mesh {}  cam {}  text {}  other {}  {}",
            archive.version(),
            archive.entries().len(),
            payload_bytes,
            png,
            sprite,
            mesh,
            camera,
            text,
            other,
            if violations.is_empty() {
                "ok".to_string()
            } else {
                format!("{} layout violation(s)", violations.len())
            }
        );
    }

    if found == 0 {
        return Err(format!(
            "no DWFB archives in {}; pass the directory that holds Paths.WAD",
            dir.display()
        ));
    }

    println!();
    println!("{found} archives, {total_entries} entries, {total_bytes} payload bytes");
    Ok(())
}

/// Print every fixed-stride `.kwd` rule table and the first record names.
fn tables(dir: &Path, all: bool, creatures: bool, traps: bool) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }

    let mut found = 0usize;
    for (file, label) in TABLES {
        let path = dir.join(file);
        if !path.is_file() {
            println!("{label:<16} {file:<20} missing");
            continue;
        }
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let table = Table::parse(&bytes).map_err(|e| format!("{file}: {e:?}"))?;
        found += 1;

        let bad = table.validate().len();
        let sample: Vec<&str> = table.names().into_iter().take(6).collect();
        println!(
            "{label:<16} {file:<20} {:>4} records x {:>5} bytes  {}{}",
            table.count(),
            table.stride(),
            sample.join(", "),
            if bad > 0 {
                format!("  ({bad} malformed)")
            } else {
                String::new()
            }
        );
        if all {
            for name in table.names() {
                println!("    {name}");
            }
        }
        if creatures && file == "Creatures.kwd" {
            print_shipped_creature_stats(&table);
        }
    }

    if found == 0 {
        return Err(format!(
            "no .kwd tables in {}; pass the install's Data/editor directory",
            dir.display()
        ));
    }

    if traps {
        print_shipped_trap_shots(dir)?;
    }

    let globals = dir.join(NON_TABLE);
    if globals.is_file() {
        let bytes = fs::read(&globals).map_err(|e| format!("{}: {e}", globals.display()))?;
        println!();
        println!(
            "{NON_TABLE} is present and is not a fixed-stride table (rejected: {}).",
            match Table::parse(&bytes) {
                Ok(_) => "unexpectedly accepted".to_string(),
                Err(error) => format!("{error:?}"),
            }
        );
    }

    println!();
    println!("{found} tables parsed");
    Ok(())
}

/// Print the recovered creature fields straight from the shipped table.
///
/// Offsets are record-relative: health `0x0F0C` and melee damage `0x0F14`
/// are `u16` fixed-point tenths; payday wage `0x0F1C` is a whole `u16`.
fn print_shipped_creature_stats(table: &Table) {
    println!();
    println!("shipped creature stats (health 0x0F0C, damage 0x0F14, pay 0x0F1C):");
    for index in 0..table.count() as usize {
        let Ok(record) = table.record(index) else {
            continue;
        };
        if record.len() < 0x0F1E {
            continue;
        }
        let name = table.name(index).unwrap_or("?");
        let word =
            |offset: usize| -> u16 { u16::from_le_bytes([record[offset], record[offset + 1]]) };
        println!(
            "  {name:<24} health {:>6.1}  damage {:>5.1}  pay {:>4}",
            word(0x0F0C) as f32 / 10.0,
            word(0x0F14) as f32 / 10.0,
            word(0x0F1C),
        );
    }
}

/// Print the trap-to-shot chain straight from the shipped tables.
///
/// Each `Traps.kwd` record names its `Shots.kwd` row in the byte at `+0x20D`
/// and that row carries the damage at `+0x98`. `Doors.kwd` rows name a trap
/// record in the byte at `+0x227`; only the magic door does.
fn print_shipped_trap_shots(dir: &Path) -> Result<(), String> {
    let read = |file: &str| -> Result<Vec<u8>, String> {
        let path = dir.join(file);
        if !path.is_file() {
            return Err(format!("{} is missing", path.display()));
        }
        fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let trap_bytes = read("Traps.kwd")?;
    let shot_bytes = read("Shots.kwd")?;
    let door_bytes = read("Doors.kwd")?;
    let traps = Table::parse(&trap_bytes).map_err(|e| format!("Traps.kwd: {e:?}"))?;
    let shots = Table::parse(&shot_bytes).map_err(|e| format!("Shots.kwd: {e:?}"))?;
    let word = |record: &[u8], offset: usize| -> u16 {
        u16::from_le_bytes([record[offset], record[offset + 1]])
    };

    println!();
    println!("shipped trap shots (Traps.kwd +0x20D -> Shots.kwd +0x98):");
    for index in 0..traps.count() as usize {
        let Ok(record) = traps.record(index) else {
            continue;
        };
        if record.len() <= 0x20D {
            continue;
        }
        let name = traps.name(index).unwrap_or("?");
        let shot = record[0x20D];
        let price = word(record, 0x1F2);
        let outcome = if shot == 0 {
            "no shot".to_string()
        } else if let Ok(row) = shots.record(usize::from(shot) - 1) {
            format!(
                "shot {shot:>2} {:<22} {:>3}",
                shots.name(usize::from(shot) - 1).unwrap_or("?"),
                word(row, 0x98)
            )
        } else {
            format!("shot {shot:>2} (names no shipped row)")
        };
        println!("  {:>2} {name:<18} {price:>4}g  {outcome}", index + 1);
    }

    let doors = Table::parse(&door_bytes).map_err(|e| format!("Doors.kwd: {e:?}"))?;
    println!();
    println!("shipped door trap rows (Doors.kwd +0x227):");
    for index in 0..doors.count() as usize {
        let Ok(record) = doors.record(index) else {
            continue;
        };
        if record.len() <= 0x227 {
            continue;
        }
        let name = doors.name(index).unwrap_or("?");
        match record[0x227] {
            0 => println!("  {name:<18} no trap"),
            row => {
                let target = traps
                    .name(usize::from(row) - 1)
                    .unwrap_or("a record that does not exist");
                println!("  {name:<18} trap {row:>2} {target}");
            }
        }
    }
    Ok(())
}

fn wad_list(path: &Path) -> Result<(), String> {
    let bytes = read_archive(path)?;
    let archive = Wad::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;

    println!(
        "{}: {} entries (version {})",
        path.display(),
        archive.entries().len(),
        archive.version()
    );
    for index in 0..archive.entries().len() {
        let name = archive.name(index).unwrap_or("<invalid name>");
        let length = archive.entries()[index].data_length;
        let kind = match (archive.name(index), archive.data(index)) {
            (Ok(entry_name), Ok(data)) => format!("{:?}", AssetKind::of_entry(entry_name, data)),
            _ => "out-of-bounds".to_string(),
        };
        println!("{index:>5}  {length:>9}  {kind:<12}  {name}");
    }

    let violations = archive.validate();
    if !violations.is_empty() {
        println!();
        println!("{} layout violation(s):", violations.len());
        for violation in &violations {
            println!("  {violation:?}");
        }
    }
    Ok(())
}

fn wad_extract(path: &Path, out_dir: &Path) -> Result<(), String> {
    let bytes = read_archive(path)?;
    let archive = Wad::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;

    let mut written = 0usize;
    let mut skipped = 0usize;
    let mut decompressed = 0usize;

    for index in 0..archive.entries().len() {
        let Ok(name) = archive.name(index) else {
            skipped += 1;
            continue;
        };
        let Some(relative) = safe_relative(name) else {
            skipped += 1;
            continue;
        };
        let Ok(raw) = archive.data(index) else {
            skipped += 1;
            continue;
        };
        // Mesh payloads are stored with the WAD's compressor; write the file
        // the game itself would hand to its loader.
        let decoded;
        let data = if freedkii_wad::kmf::is_compressed(raw) {
            decoded = freedkii_wad::kmf::decompress(raw).map_err(|e| format!("{name}: {e}"))?;
            decompressed += 1;
            &decoded[..]
        } else {
            raw
        };

        let target = out_dir.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&target, data).map_err(|e| format!("{}: {e}", target.display()))?;
        written += 1;
    }

    println!(
        "wrote {written} files to {}{}{}",
        out_dir.display(),
        if decompressed > 0 {
            format!(", {decompressed} decompressed")
        } else {
            String::new()
        },
        if skipped > 0 {
            format!(", skipped {skipped} unsafe or invalid entries")
        } else {
            String::new()
        }
    );
    Ok(())
}

/// Decode every `PSFB` sheet in an archive into one PNG per frame.
///
/// The sheet palette is not shipped by the retail game, so the frames use the
/// Windows halftone approximation from `freedkii-wad`. Shapes are exact; the
/// colours are not authoritative.
fn wad_sprites(path: &Path, out_dir: &Path) -> Result<(), String> {
    let bytes = read_archive(path)?;
    let archive = Wad::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;

    let mut sheets = 0usize;
    let mut frames = 0usize;
    for index in 0..archive.entries().len() {
        let (Ok(name), Ok(data)) = (archive.name(index), archive.data(index)) else {
            continue;
        };
        if AssetKind::of(data) != AssetKind::SpriteSheet {
            continue;
        }
        let sheet =
            freedkii_wad::sprite::SpriteSheet::parse(data).map_err(|e| format!("{name}: {e}"))?;
        let normalised = name.replace('\\', "/");
        let stem = Path::new(&normalised)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("sprites")
            .to_string();
        for (frame_index, frame) in sheet.frames().iter().enumerate() {
            let mut image =
                freedkii_render::Framebuffer::new(frame.width() as usize, frame.height() as usize);
            image.pixels = frame.rgba(&freedkii_wad::sprite::HALFTONE_PALETTE);
            let target = out_dir.join(format!("{stem}-{frame_index:02}.png"));
            fs::write(&target, freedkii_render::png_bytes(&image))
                .map_err(|e| format!("{}: {e}", target.display()))?;
            frames += 1;
        }
        sheets += 1;
    }

    println!(
        "decoded {frames} frames from {sheets} PSFB sheets into {}",
        out_dir.display()
    );
    println!("note: the original sheet palette is not in the retail data; colours use a halftone approximation");
    Ok(())
}

/// Print every `.KCS` camera path with its keyframe count and bounds.
///
/// `Paths.WAD`'s own `Engine Path Info.txt` names what each path is for; the
/// reader is in `freedkii-wad::kcs`.
fn wad_paths(path: &Path) -> Result<(), String> {
    let bytes = read_archive(path)?;
    let archive = Wad::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;

    let mut paths = 0usize;
    let mut frames = 0usize;
    for index in 0..archive.entries().len() {
        let (Ok(name), Ok(data)) = (archive.name(index), archive.data(index)) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".kcs") {
            continue;
        }
        let path = freedkii_wad::kcs::CameraPath::parse(data)
            .map_err(|e| format!("{name}: {e}"))?;
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (mut fov_min, mut fov_max) = (f32::MAX, f32::MIN);
        for frame in path.frames() {
            for axis in 0..3 {
                min[axis] = min[axis].min(frame.position[axis]);
                max[axis] = max[axis].max(frame.position[axis]);
            }
            fov_min = fov_min.min(frame.fov_radians);
            fov_max = fov_max.max(frame.fov_radians);
        }
        println!(
            "{name}: {} keyframes, position x {:.2}..{:.2} y {:.2}..{:.2} z {:.2}..{:.2}, fov {:.2}..{:.2} rad",
            path.len(),
            min[0],
            max[0],
            min[1],
            max[1],
            min[2],
            max[2],
            fov_min,
            fov_max
        );
        paths += 1;
        frames += path.len();
    }

    if paths == 0 {
        return Err(format!("no .KCS camera paths in {}", path.display()));
    }
    println!("{frames} keyframes across {paths} camera paths");
    Ok(())
}

/// Asset names use `\` separators; validate before touching disk.
fn safe_relative(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(name.replace('\\', "/"));
    if path.is_absolute() {
        return None;
    }
    let mut depth = 0i32;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if depth == 0 {
        None
    } else {
        Some(path)
    }
}
