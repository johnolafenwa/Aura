// Catalogue data from SPEC.md. The application needs no files at runtime.
pub const GOODS: [&str; 20] = [
    "water", "grain", "flour", "bread", "fish", "wood", "stone", "ore", "coal", "iron", "tools",
    "fiber", "cloth", "herbs", "tonic", "bricks", "glass", "arms", "books", "spice",
];
pub mod goods {
    pub const WATER: usize = 0;
    pub const GRAIN: usize = 1;
    pub const FLOUR: usize = 2;
    pub const BREAD: usize = 3;
    pub const FISH: usize = 4;
    pub const WOOD: usize = 5;
    pub const STONE: usize = 6;
    pub const ORE: usize = 7;
    pub const COAL: usize = 8;
    pub const IRON: usize = 9;
    pub const TOOLS: usize = 10;
    pub const FIBER: usize = 11;
    pub const CLOTH: usize = 12;
    pub const HERBS: usize = 13;
    pub const TONIC: usize = 14;
    pub const BRICKS: usize = 15;
    pub const GLASS: usize = 16;
    pub const ARMS: usize = 17;
    pub const BOOKS: usize = 18;
    pub const SPICE: usize = 19;
}
pub const BUILDINGS: [&str; 32] = [
    "empty",
    "hall",
    "road",
    "house",
    "farm",
    "well",
    "mill",
    "oven",
    "pier",
    "camp",
    "pit",
    "mine",
    "kiln",
    "forge",
    "smith",
    "garden",
    "clinic",
    "weaver",
    "flax",
    "depot",
    "watch",
    "school",
    "tower",
    "press",
    "glassworks",
    "armory",
    "market",
    "park",
    "pump",
    "lab",
    "inn",
    "guild",
];
pub mod buildings {
    pub const EMPTY: usize = 0;
    pub const HALL: usize = 1;
    pub const ROAD: usize = 2;
    pub const HOUSE: usize = 3;
    pub const FARM: usize = 4;
    pub const WELL: usize = 5;
    pub const MILL: usize = 6;
    pub const OVEN: usize = 7;
    pub const PIER: usize = 8;
    pub const CAMP: usize = 9;
    pub const PIT: usize = 10;
    pub const MINE: usize = 11;
    pub const KILN: usize = 12;
    pub const FORGE: usize = 13;
    pub const SMITH: usize = 14;
    pub const GARDEN: usize = 15;
    pub const CLINIC: usize = 16;
    pub const WEAVER: usize = 17;
    pub const FLAX: usize = 18;
    pub const DEPOT: usize = 19;
    pub const WATCH: usize = 20;
    pub const SCHOOL: usize = 21;
    pub const TOWER: usize = 22;
    pub const PRESS: usize = 23;
    pub const GLASSWORKS: usize = 24;
    pub const ARMORY: usize = 25;
    pub const MARKET: usize = 26;
    pub const PARK: usize = 27;
    pub const PUMP: usize = 28;
    pub const LAB: usize = 29;
    pub const INN: usize = 30;
    pub const GUILD: usize = 31;
}
pub const TECHNOLOGIES: [&str; 15] = [
    "mining",
    "masonry",
    "weaving",
    "medicine",
    "trade",
    "guard",
    "steam",
    "letters",
    "optics",
    "irrigation",
    "sanitation",
    "charter",
    "navigation",
    "engineering",
    "academy",
];
pub mod technologies {
    pub const MINING: usize = 0;
    pub const MASONRY: usize = 1;
    pub const WEAVING: usize = 2;
    pub const MEDICINE: usize = 3;
    pub const TRADE: usize = 4;
    pub const GUARD: usize = 5;
    pub const STEAM: usize = 6;
    pub const LETTERS: usize = 7;
    pub const OPTICS: usize = 8;
    pub const IRRIGATION: usize = 9;
    pub const SANITATION: usize = 10;
    pub const CHARTER: usize = 11;
    pub const NAVIGATION: usize = 12;
    pub const ENGINEERING: usize = 13;
    pub const ACADEMY: usize = 14;
}
pub const POLICIES: [&str; 6] = [
    "balanced", "growth", "industry", "welfare", "defense", "learning",
];
pub mod policies {
    pub const GROWTH: usize = 1;
    pub const INDUSTRY: usize = 2;
    pub const WELFARE: usize = 3;
    pub const DEFENSE: usize = 4;
    pub const LEARNING: usize = 5;
}
pub mod units {
    pub const SHIELD: usize = 1;
    pub const MEDIC: usize = 3;
    pub const SCOUT: usize = 4;
    pub const KNIGHT: usize = 5;
    pub const BRUTE: usize = 8;
    pub const SHAMAN: usize = 9;
    pub const WOLF: usize = 10;
    pub const CAPTAIN: usize = 11;
}
pub const BONUS: [[i64; 6]; 6] = [
    [6, 0, 0, 0, 0, 0],
    [4, 1, 0, 0, 0, 2],
    [7, -1, 0, 1, 0, 0],
    [3, 3, 0, 0, 0, 1],
    [7, -1, 6, 0, 0, 0],
    [5, 0, 0, 0, 3, 0],
];
pub const PROFILE: [[i64; 7]; 12] = [
    [18, 6, 1, 1, 2, 4, 0],
    [30, 5, 4, 1, 1, 3, 0],
    [14, 7, 0, 3, 2, 6, 1],
    [15, 4, 0, 1, 2, 5, 1],
    [13, 5, 1, 1, 3, 9, 1],
    [26, 9, 3, 1, 2, 7, 0],
    [12, 6, 0, 2, 2, 5, 1],
    [19, 7, 1, 1, 2, 6, 0],
    [32, 9, 2, 1, 1, 2, 0],
    [16, 5, 0, 3, 1, 4, 1],
    [11, 5, 0, 1, 4, 8, 1],
    [27, 8, 3, 1, 2, 7, 0],
];
pub const ITEM: [[i64; 5]; 20] = [
    [170, 2, 110, 90, 1],
    [80, 4, 36, 50, 3],
    [30, 6, 16, 25, 4],
    [94, 10, 54, 40, 12],
    [50, 8, 22, 32, 19],
    [175, 5, 60, 60, 0],
    [130, 6, 45, 50, 0],
    [36, 9, 12, 32, 0],
    [38, 7, 12, 36, 0],
    [26, 16, 12, 22, 0],
    [30, 25, 12, 20, 0],
    [42, 5, 12, 36, 2],
    [24, 13, 10, 28, 0],
    [30, 9, 9, 24, 6],
    [15, 24, 8, 14, 2],
    [32, 11, 10, 30, 0],
    [18, 17, 8, 18, 0],
    [12, 34, 6, 14, 0],
    [9, 32, 4, 14, 0],
    [7, 30, 3, 12, 3],
];
#[derive(Clone, Copy)]
pub struct Blueprint {
    pub terrain: &'static str,
    pub wood: i64,
    pub stone: i64,
    pub coins: i64,
    pub workers: i64,
    pub upkeep: i64,
    pub power: i64,
    pub pollution: i64,
    pub tech: Option<usize>,
    pub inputs: &'static [(usize, i64)],
    pub outputs: &'static [(usize, i64)],
}
pub const PLAN: [Blueprint; 32] = [
    Blueprint {
        terrain: ".",
        wood: 0,
        stone: 0,
        coins: 0,
        workers: 0,
        upkeep: 0,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: ".",
        wood: 0,
        stone: 0,
        coins: 0,
        workers: 0,
        upkeep: 0,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: ".",
        wood: 1,
        stone: 2,
        coins: 1,
        workers: 0,
        upkeep: 0,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "pfhc",
        wood: 6,
        stone: 3,
        coins: 6,
        workers: 0,
        upkeep: 0,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "pfm",
        wood: 5,
        stone: 1,
        coins: 5,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[(goods::WATER, 2)],
        outputs: &[(goods::GRAIN, 10)],
    },
    Blueprint {
        terrain: "pcm",
        wood: 3,
        stone: 4,
        coins: 6,
        workers: 1,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[(goods::WATER, 24)],
    },
    Blueprint {
        terrain: "ph",
        wood: 6,
        stone: 3,
        coins: 8,
        workers: 1,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[(goods::GRAIN, 6)],
        outputs: &[(goods::FLOUR, 6)],
    },
    Blueprint {
        terrain: "phc",
        wood: 3,
        stone: 6,
        coins: 8,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 1,
        tech: None,
        inputs: &[(goods::FLOUR, 5), (goods::WOOD, 1)],
        outputs: &[(goods::BREAD, 13)],
    },
    Blueprint {
        terrain: "c",
        wood: 7,
        stone: 2,
        coins: 10,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[(goods::FISH, 10)],
    },
    Blueprint {
        terrain: "f",
        wood: 3,
        stone: 1,
        coins: 5,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[(goods::WOOD, 8)],
    },
    Blueprint {
        terrain: "hb",
        wood: 5,
        stone: 3,
        coins: 6,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 1,
        tech: None,
        inputs: &[],
        outputs: &[(goods::STONE, 7)],
    },
    Blueprint {
        terrain: "hb",
        wood: 7,
        stone: 5,
        coins: 12,
        workers: 3,
        upkeep: 2,
        power: 0,
        pollution: 2,
        tech: Some(technologies::MINING),
        inputs: &[(goods::TOOLS, 1)],
        outputs: &[(goods::ORE, 8), (goods::COAL, 5)],
    },
    Blueprint {
        terrain: "phb",
        wood: 4,
        stone: 7,
        coins: 9,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 2,
        tech: Some(technologies::MASONRY),
        inputs: &[(goods::STONE, 3), (goods::COAL, 1)],
        outputs: &[(goods::BRICKS, 6)],
    },
    Blueprint {
        terrain: "phb",
        wood: 6,
        stone: 8,
        coins: 14,
        workers: 2,
        upkeep: 2,
        power: 0,
        pollution: 3,
        tech: Some(technologies::MINING),
        inputs: &[(goods::ORE, 4), (goods::COAL, 2)],
        outputs: &[(goods::IRON, 5)],
    },
    Blueprint {
        terrain: "pfh",
        wood: 6,
        stone: 5,
        coins: 13,
        workers: 2,
        upkeep: 2,
        power: 0,
        pollution: 1,
        tech: Some(technologies::MINING),
        inputs: &[(goods::IRON, 2), (goods::WOOD, 1)],
        outputs: &[(goods::TOOLS, 4)],
    },
    Blueprint {
        terrain: "pfm",
        wood: 4,
        stone: 1,
        coins: 6,
        workers: 1,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[(goods::WATER, 1)],
        outputs: &[(goods::HERBS, 5)],
    },
    Blueprint {
        terrain: "phc",
        wood: 8,
        stone: 8,
        coins: 20,
        workers: 2,
        upkeep: 2,
        power: 0,
        pollution: 0,
        tech: Some(technologies::MEDICINE),
        inputs: &[(goods::HERBS, 3), (goods::WATER, 1)],
        outputs: &[(goods::TONIC, 3)],
    },
    Blueprint {
        terrain: "pfc",
        wood: 6,
        stone: 3,
        coins: 9,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: Some(technologies::WEAVING),
        inputs: &[(goods::FIBER, 5)],
        outputs: &[(goods::CLOTH, 4)],
    },
    Blueprint {
        terrain: "pfm",
        wood: 4,
        stone: 1,
        coins: 5,
        workers: 1,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: Some(technologies::WEAVING),
        inputs: &[(goods::WATER, 1)],
        outputs: &[(goods::FIBER, 9)],
    },
    Blueprint {
        terrain: "phc",
        wood: 9,
        stone: 4,
        coins: 9,
        workers: 0,
        upkeep: 0,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "phb",
        wood: 6,
        stone: 8,
        coins: 14,
        workers: 1,
        upkeep: 2,
        power: 0,
        pollution: 0,
        tech: Some(technologies::GUARD),
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "pfc",
        wood: 8,
        stone: 5,
        coins: 15,
        workers: 2,
        upkeep: 2,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "ph",
        wood: 8,
        stone: 7,
        coins: 20,
        workers: 2,
        upkeep: 2,
        power: 0,
        pollution: 1,
        tech: Some(technologies::STEAM),
        inputs: &[(goods::COAL, 3)],
        outputs: &[],
    },
    Blueprint {
        terrain: "ph",
        wood: 7,
        stone: 8,
        coins: 16,
        workers: 2,
        upkeep: 2,
        power: 1,
        pollution: 1,
        tech: Some(technologies::LETTERS),
        inputs: &[(goods::WOOD, 3), (goods::CLOTH, 1)],
        outputs: &[(goods::BOOKS, 3)],
    },
    Blueprint {
        terrain: "hcb",
        wood: 5,
        stone: 9,
        coins: 18,
        workers: 2,
        upkeep: 2,
        power: 2,
        pollution: 2,
        tech: Some(technologies::OPTICS),
        inputs: &[(goods::STONE, 3), (goods::COAL, 1)],
        outputs: &[(goods::GLASS, 4)],
    },
    Blueprint {
        terrain: "phb",
        wood: 7,
        stone: 8,
        coins: 18,
        workers: 2,
        upkeep: 2,
        power: 2,
        pollution: 1,
        tech: Some(technologies::GUARD),
        inputs: &[(goods::IRON, 3), (goods::WOOD, 1)],
        outputs: &[(goods::ARMS, 3)],
    },
    Blueprint {
        terrain: "phc",
        wood: 10,
        stone: 5,
        coins: 12,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "pfm",
        wood: 5,
        stone: 3,
        coins: 7,
        workers: 0,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: None,
        inputs: &[],
        outputs: &[],
    },
    Blueprint {
        terrain: "pcm",
        wood: 4,
        stone: 6,
        coins: 14,
        workers: 1,
        upkeep: 1,
        power: 2,
        pollution: 0,
        tech: Some(technologies::STEAM),
        inputs: &[],
        outputs: &[(goods::WATER, 44)],
    },
    Blueprint {
        terrain: "phc",
        wood: 8,
        stone: 10,
        coins: 24,
        workers: 3,
        upkeep: 3,
        power: 3,
        pollution: 0,
        tech: Some(technologies::OPTICS),
        inputs: &[(goods::GLASS, 1), (goods::BOOKS, 1)],
        outputs: &[],
    },
    Blueprint {
        terrain: "phc",
        wood: 8,
        stone: 4,
        coins: 11,
        workers: 2,
        upkeep: 1,
        power: 0,
        pollution: 0,
        tech: Some(technologies::TRADE),
        inputs: &[(goods::BREAD, 2), (goods::FISH, 1)],
        outputs: &[],
    },
    Blueprint {
        terrain: "phc",
        wood: 8,
        stone: 10,
        coins: 24,
        workers: 3,
        upkeep: 3,
        power: 2,
        pollution: 0,
        tech: Some(technologies::CHARTER),
        inputs: &[(goods::CLOTH, 1), (goods::TOOLS, 1)],
        outputs: &[],
    },
];
#[derive(Clone, Copy)]
pub struct Study {
    pub science: i64,
    pub coins: i64,
    pub parent: Option<usize>,
    pub good: usize,
    pub amount: i64,
    pub fame: i64,
}
pub const STUDY: [Study; 15] = [
    Study {
        science: 16,
        coins: 9,
        parent: None,
        good: goods::WOOD,
        amount: 3,
        fame: 2,
    },
    Study {
        science: 24,
        coins: 10,
        parent: Some(technologies::MINING),
        good: goods::STONE,
        amount: 4,
        fame: 3,
    },
    Study {
        science: 22,
        coins: 9,
        parent: None,
        good: goods::FIBER,
        amount: 5,
        fame: 2,
    },
    Study {
        science: 30,
        coins: 12,
        parent: None,
        good: goods::HERBS,
        amount: 6,
        fame: 3,
    },
    Study {
        science: 36,
        coins: 15,
        parent: None,
        good: goods::CLOTH,
        amount: 2,
        fame: 4,
    },
    Study {
        science: 42,
        coins: 16,
        parent: Some(technologies::MINING),
        good: goods::IRON,
        amount: 4,
        fame: 5,
    },
    Study {
        science: 56,
        coins: 24,
        parent: Some(technologies::MASONRY),
        good: goods::COAL,
        amount: 6,
        fame: 5,
    },
    Study {
        science: 40,
        coins: 18,
        parent: Some(technologies::WEAVING),
        good: goods::CLOTH,
        amount: 4,
        fame: 4,
    },
    Study {
        science: 64,
        coins: 25,
        parent: Some(technologies::STEAM),
        good: goods::GLASS,
        amount: 3,
        fame: 6,
    },
    Study {
        science: 60,
        coins: 20,
        parent: Some(technologies::MASONRY),
        good: goods::TOOLS,
        amount: 4,
        fame: 5,
    },
    Study {
        science: 54,
        coins: 20,
        parent: Some(technologies::MEDICINE),
        good: goods::TONIC,
        amount: 3,
        fame: 6,
    },
    Study {
        science: 82,
        coins: 30,
        parent: Some(technologies::TRADE),
        good: goods::BOOKS,
        amount: 3,
        fame: 8,
    },
    Study {
        science: 76,
        coins: 26,
        parent: Some(technologies::OPTICS),
        good: goods::GLASS,
        amount: 4,
        fame: 7,
    },
    Study {
        science: 96,
        coins: 30,
        parent: Some(technologies::STEAM),
        good: goods::BRICKS,
        amount: 8,
        fame: 9,
    },
    Study {
        science: 120,
        coins: 40,
        parent: Some(technologies::LETTERS),
        good: goods::BOOKS,
        amount: 5,
        fame: 12,
    },
];
