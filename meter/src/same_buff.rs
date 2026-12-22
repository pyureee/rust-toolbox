//! Buffs that do the same job under different ids.
//!
//! The game gives one buff a new id for each rank, item, patch or event. An alert rule
//! that knows only the old id would warn while the buff is there, so the timed alerts
//! accept every id of the group. The names come from the game's own buff table.
//! A helper buff without a time limit (like 801510 beside Energy Stars) stays out: it
//! would hide that the real one is about to end.

const GROUPS: &[&[u32]] = &[
    // Everful Nostrum, Multi-Nostrum, Prime Battle Solution
    &[
        4020, 4021, 4022, 4023, 4024, 4025, 4030, 4031, 4032, 4033, 4040, 4041, 4042, 4043, 4044,
        4045, 4046, 4047, 4048, 6042, 6043, 6044, 6045, 6046, 6060, 6061, 6062, 6063, 6064,
    ],
    // Bravery and Canephora potions
    &[4830, 4831, 4832, 4833, 4841, 4861, 4886, 4953, 4955, 6047, 6067, 5000013, 5060001],
    // Noctenium elixirs
    &[920, 921, 922, 929, 6054, 6066],
    // Food
    &[
        6065, 6049, 6050, 6051, 6052, 6053, 70201, 70202, 70203, 70205, 70206, 70211, 70212, 70213,
        70214, 70215, 70216, 70221, 70222, 70223, 70224, 70225, 70226, 70227, 70228, 70231, 70232,
        70233, 70234, 70235, 70241, 70242, 70243, 70244, 70245, 70247, 70248, 70249, 70250, 70257,
        70261, 70262, 70263, 70264,
    ],
    // Endurance debuffs of the melee classes: Debilitate, Combative Strike, Jackhammer.
    // Only the strongest one stays on the boss.
    &[
        101200, 101210, 101220, 200300, 200301, 200302, 3012020, 10153140, 10153142, 100020502,
    ],
    // Triple Nemesis and Volley of Curses
    &[203, 204, 27160, 28090, 700800, 700820, 3012021],
    // Traverse Cut: one stacking buff, or one that is full from the start
    &[101300, 101301, 3012044],
    // Warrior stances
    &[100100, 100101, 100102, 100103, 100150, 100200, 100201, 100202, 100203, 102010],
    // Overpower
    &[300300, 300301, 300330],
    // Flurry of Blows, Unchained Anger
    &[400500, 400501, 400508],
    // Unleash
    &[401705, 100022400, 999001039],
    // Energy Stars
    &[801500, 801501, 801502, 801503, 801550],
    // Thrall of Vengeance
    &[702003, 3012011, 98000107],
    // Mystic auras: Tenacious, Merciless, Swift
    &[700300, 700330, 77771003],
    &[700600, 700601, 700602, 700603],
    &[700700, 700701],
];

/// The other ids of the same buff.
pub fn others(id: u32) -> impl Iterator<Item = u32> {
    GROUPS
        .iter()
        .filter(move |group| group.contains(&id))
        .flat_map(|group| group.iter().copied())
        .filter(move |other| *other != id)
}
