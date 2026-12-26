//! Where a program keeps the variables that the engine uses.
//!
//! The original relies on fixed positions, which differ between Quake and
//! QuakeWorld. Looking them up by name works with both.

use progs::{Error, Progs, Result};

macro_rules! lookup_table {
    ($table:ident, $lookup:ident, needed: $($needed:ident)*, optional: $($optional:ident)*) => {
        // The names are QuakeC's.
        #[allow(non_snake_case)]
        pub(crate) struct $table {
            $(pub $needed: usize,)*
            $(pub $optional: Option<usize>,)*
        }

        impl $table {
            pub fn new(progs: &Progs) -> Result<Self> {
                let find = |name| progs.$lookup(name).map(|def| def.offset);
                Ok(Self {
                    $($needed: find(stringify!($needed)).ok_or_else(|| {
                        Error::new(concat!("QuakeC program has no ", stringify!($needed)))
                    })?,)*
                    $($optional: find(stringify!($optional)),)*
                })
            }
        }
    };
}

lookup_table!(Fields, field,
    needed:
        modelindex absmin absmax ltime movetype solid origin velocity angles avelocity
        model frame skin mins maxs size touch think blocked nextthink groundentity
        health weaponmodel weaponframe currentammo takedamage chain view_ofs
        button0 button2 impulse fixangle v_angle netname enemy flags colormap team
        teleport_time armorvalue waterlevel watertype ideal_yaw yaw_speed goalentity
        spawnflags owner effects items weapon ammo_shells ammo_nails ammo_rockets
        ammo_cells frags dmg_take dmg_save dmg_inflictor,
    optional: gravity maxspeed punchangle alpha);

lookup_table!(Globals, global,
    needed:
        other time frametime force_retouch mapname serverflags total_secrets
        total_monsters found_secrets killed_monsters parm1 v_forward v_up v_right
        trace_allsolid trace_startsolid trace_fraction trace_endpos trace_plane_normal
        trace_plane_dist trace_ent trace_inopen trace_inwater
        StartFrame PlayerPreThink PlayerPostThink ClientConnect PutClientInServer
        SetNewParms SetChangeParms ClientDisconnect msg_entity,
    optional: deathmatch coop newmis);

/// The one name that Rust reserves.
pub(crate) fn self_global(progs: &Progs) -> Result<usize> {
    progs
        .global("self")
        .map(|def| def.offset)
        .ok_or_else(|| Error::new("QuakeC program has no self"))
}
