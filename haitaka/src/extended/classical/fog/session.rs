//! JSON requests: the views a player was shown go in, ranked moves come out.
use super::super::compact::{Board, HAND_KINDS, SQUARES, Step};
use super::super::nnue::Network;
use super::board::{Bits, View};
use super::policy::Policy;
use super::*;

/// A view as the board shows it: `cells[file - 1][rank - 1]` is null where
/// unseen, `[]` where visibly empty, or `[color, piece]`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireView {
    cells: Vec<Vec<Option<WireCell>>>,
    hand: BTreeMap<String, u8>,
    turn: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum WireCell {
    Piece(u8, String),
    Empty([u8; 0]),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    /// The player to move for: 0 or 1.
    side: u8,
    /// Every view since the start, the current one last.
    views: Vec<WireView>,
    /// Where the game started, if not from the usual position.
    #[serde(default)]
    start: Option<WirePosition<ClassicalState, ClassicalPiece>>,
    #[serde(default)]
    seed: u64,
    #[serde(default)]
    timeout_ms: Option<u32>,
    #[serde(default)]
    node_budget: Option<u64>,
    /// `name=value,...` over the default [`FogParams`].
    #[serde(default)]
    params: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WireChoice {
    #[serde(rename = "move")]
    mv: FogMove,
    value: f32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    /// Best first. The first legal one is the move to play: only a pawn drop
    /// that mates is refused, which its player may be unable to know.
    ranking: Vec<WireChoice>,
    score: i32,
    nodes: u64,
    depth: u32,
    samples: usize,
}

fn piece(id: &str) -> Result<usize, String> {
    let found = Gorimuchu::PIECES.iter().position(|def| def.id == id);
    found.ok_or_else(|| format!("unknown piece {id}"))
}

impl WireView {
    fn of(view: &View) -> Self {
        let id = |kind: usize| Gorimuchu::PIECES[kind].id.to_string();
        let cell = |at: usize| match (view.seen >> at & 1, view.cells[at]) {
            (0, _) => None,
            (_, 0) => Some(WireCell::Empty([])),
            (_, cell) => Some(WireCell::Piece(
                (cell - 1) & 1,
                id(usize::from(cell - 1) >> 1),
            )),
        };
        let hand = view
            .hand
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0);
        Self {
            cells: (0..9)
                .map(|file| (file * 9..file * 9 + 9).map(cell).collect())
                .collect(),
            hand: hand.map(|(kind, &count)| (id(kind), count)).collect(),
            turn: view.side_to_move,
        }
    }

    fn view(&self, side: u8) -> Result<View, String> {
        let mut view = View {
            side,
            side_to_move: self.turn,
            seen: 0,
            cells: [0; SQUARES],
            hand: [0; HAND_KINDS],
        };
        if self.turn > 1 || self.cells.len() != 9 || self.cells.iter().any(|c| c.len() != 9) {
            return Err("a view needs 9 files of 9 ranks and a turn of 0 or 1".into());
        }
        for (at, cell) in self.cells.iter().flatten().enumerate() {
            let Some(cell) = cell else { continue };
            view.seen |= 1 << at;
            if let WireCell::Piece(color, id) = cell {
                if *color > 1 {
                    return Err("a piece needs color 0 or 1".into());
                }
                view.cells[at] = piece(id)? as u8 * 2 + color + 1;
            }
        }
        for (id, &count) in &self.hand {
            let kind = piece(id)?;
            *view.hand.get_mut(kind).ok_or("piece cannot be in hand")? = count;
        }
        Ok(view)
    }
}

/// What `side` sees of a complete position: a view for [`FogSession`].
pub fn view_json(position: &str, side: u8) -> Result<String, String> {
    if side > 1 {
        return Err("side must be 0 or 1".into());
    }
    let game = ClassicalGame::<Gorimuchu>::parse(position)?;
    let view = FogGame::from_position(game.current()).view(side);
    serde_json::to_string(&WireView::of(&view)).map_err(|e| e.to_string())
}

/// The viewer's move between two views, read off its own pieces.
fn own_step(before: &View, after: &View) -> Option<Step> {
    let own = |view: &View, at: usize| {
        let cell = view.cells[at];
        (cell != 0 && (cell - 1) & 1 == view.side).then(|| cell - 1)
    };
    let changed = |old: &View, new: &View| {
        let mut squares =
            Bits(old.seen).filter(|&at| own(old, at).is_some() && own(new, at) != own(old, at));
        let square = squares.next();
        squares.next().is_none().then_some(square)
    };
    let to = changed(after, before)??;
    let from = match changed(before, after)? {
        Some(at) => at,
        None => {
            let kind = (0..HAND_KINDS).find(|&kind| after.hand[kind] < before.hand[kind])?;
            SQUARES + kind
        }
    };
    Some(Step {
        from: from as u8,
        to: to as u8,
        code: own(after, to)?,
    })
}

/// Players that follow a game across requests, one per side. Views already
/// seen are not tracked again; anything else starts over, with the same result.
#[derive(Default)]
pub struct FogSession {
    sides: [Option<Followed>; 2],
}

struct Followed {
    player: FogPlayer,
    start: Board,
    seed: u64,
    views: Vec<View>,
}

impl FogSession {
    pub fn search_json<N: Network<Gorimuchu>>(
        &mut self,
        request: &str,
        policy: &Policy,
        model: Option<&N>,
    ) -> Result<String, String> {
        let request: Request = serde_json::from_str(request).map_err(|e| e.to_string())?;
        if request.side > 1 {
            return Err("side must be 0 or 1".into());
        }
        let game = match &request.start {
            Some(wire) => FogGame::from_position(&Position::from_wire(wire)?),
            None => FogGame::start(),
        };
        let views: Vec<_> = request
            .views
            .iter()
            .map(|view| view.view(request.side))
            .collect::<Result<_, _>>()?;
        let last = views.last().ok_or("no views")?;
        if last.side_to_move != request.side {
            return Err("it is not this side's turn".into());
        }
        let params = FogParams::parse(&request.params)?;
        let followed = &mut self.sides[usize::from(request.side)];
        // Forgotten if the views turn out to be invalid.
        let known = followed.take();
        let known = Followed::follow(known, &game, params, request.seed, views, policy)?;
        let player = &followed.insert(known).player;
        let limits = Limits {
            nodes: request.node_budget.unwrap_or(u64::MAX),
            milliseconds: request.timeout_ms.unwrap_or(u32::MAX),
            depth: 20,
        };
        if request.node_budget.is_none() && request.timeout_ms.is_none() {
            return Err("give nodeBudget or timeoutMs".into());
        }
        let decision = match model {
            Some(model) => player.search_with_nnue(limits, policy, model),
            None => player.search(limits, policy),
        };
        let response = Response {
            ranking: decision
                .ranking
                .iter()
                .map(|choice| WireChoice {
                    mv: choice.mv,
                    value: choice.value,
                })
                .collect(),
            score: decision.score,
            nodes: decision.nodes,
            depth: decision.depth,
            samples: decision.samples,
        };
        serde_json::to_string(&response).map_err(|e| e.to_string())
    }
}

impl Followed {
    fn follow(
        known: Option<Self>,
        game: &FogGame,
        params: FogParams,
        seed: u64,
        views: Vec<View>,
        policy: &Policy,
    ) -> Result<Self, String> {
        let known = known.filter(|known| {
            known.start == *game.board()
                && known.seed == seed
                && known.player.params == params
                && views.starts_with(&known.views)
        });
        let mut out = match known {
            Some(known) => known,
            None if views[0] != game.view(views[0].side) => {
                return Err("the first view is not the start of the game".into());
            }
            None => Self {
                player: FogPlayer::new(game, views[0].side, params, seed),
                start: game.board().clone(),
                seed,
                views: vec![views[0]],
            },
        };
        for pair in views[out.views.len() - 1..].windows(2) {
            let (before, after) = (&pair[0], &pair[1]);
            if before.side_to_move == after.side_to_move {
                return Err("the turn must change with every view".into());
            }
            if before.side_to_move == before.side {
                let step =
                    own_step(before, after).ok_or("two views do not differ by one own move")?;
                out.player.belief.own_move(step, after);
            } else {
                out.player.belief.enemy_move(after, policy);
            }
        }
        out.views = views;
        Ok(out)
    }
}
