#include <stdarg.h>
#include "quakedef.h"

typedef struct
{
	const dclipnode_t	*nodes;
	int					num_nodes;
	int					first_node;
	const mplane_t		*planes;
} ref_hull_t;

typedef struct
{
	vec3_t		origin;
	int			is_bsp;
	ref_hull_t	hulls[2];
	vec3_t		mins, maxs;
} ref_ent_t;

typedef struct
{
	vec3_t	origin, angles, velocity;
	int		oldbuttons;
	float	waterjumptime;
	int		dead, spectator;
} ref_state_t;

typedef struct
{
	int		msec;
	vec3_t	angles;
	int		forwardmove, sidemove, upmove, buttons;
} ref_cmd_t;

typedef struct
{
	int		onground, waterlevel, watertype;
	int		numtouch;
	int		touchindex[MAX_PHYSENTS];
} ref_result_t;

void Sys_Error (char *error, ...)
{
	va_list	args;

	va_start (args, error);
	vfprintf (stderr, error, args);
	va_end (args);
	abort ();
}

void Con_Printf (char *fmt, ...) {}
void Con_DPrintf (char *fmt, ...) {}

static model_t	models[MAX_PHYSENTS];

void ref_player_move (ref_state_t *state, const ref_cmd_t *cmd, const movevars_t *vars,
	const ref_ent_t *ents, int numents, ref_result_t *result)
{
	int			i, j;
	physent_t	*pe;
	hull_t		*hull;

	Pmove_Init ();
	memset (&pmove, 0, sizeof(pmove));
	movevars = *vars;

	/* PlayerMove leaves these alone for spectators */
	onground = -1;
	waterlevel = 0;
	watertype = CONTENTS_EMPTY;

	VectorCopy (state->origin, pmove.origin);
	VectorCopy (state->angles, pmove.angles);
	VectorCopy (state->velocity, pmove.velocity);
	pmove.oldbuttons = state->oldbuttons;
	pmove.waterjumptime = state->waterjumptime;
	pmove.dead = state->dead;
	pmove.spectator = state->spectator;

	pmove.cmd.msec = cmd->msec;
	VectorCopy (cmd->angles, pmove.cmd.angles);
	pmove.cmd.forwardmove = cmd->forwardmove;
	pmove.cmd.sidemove = cmd->sidemove;
	pmove.cmd.upmove = cmd->upmove;
	pmove.cmd.buttons = cmd->buttons;

	pmove.numphysent = numents;
	for (i=0 ; i<numents ; i++)
	{
		pe = &pmove.physents[i];
		VectorCopy (ents[i].origin, pe->origin);
		VectorCopy (ents[i].mins, pe->mins);
		VectorCopy (ents[i].maxs, pe->maxs);
		if (!ents[i].is_bsp)
			continue;
		pe->model = &models[i];
		for (j=0 ; j<2 ; j++)
		{
			hull = &models[i].hulls[j];
			hull->clipnodes = (dclipnode_t *)ents[i].hulls[j].nodes;
			hull->planes = (mplane_t *)ents[i].hulls[j].planes;
			hull->firstclipnode = ents[i].hulls[j].first_node;
			hull->lastclipnode = ents[i].hulls[j].num_nodes - 1;
		}
	}

	PlayerMove ();

	VectorCopy (pmove.origin, state->origin);
	VectorCopy (pmove.angles, state->angles);
	VectorCopy (pmove.velocity, state->velocity);
	state->oldbuttons = pmove.oldbuttons;
	state->waterjumptime = pmove.waterjumptime;

	result->onground = onground;
	result->waterlevel = waterlevel;
	result->watertype = watertype;
	result->numtouch = pmove.numtouch;
	memcpy (result->touchindex, pmove.touchindex, sizeof(result->touchindex));
}
