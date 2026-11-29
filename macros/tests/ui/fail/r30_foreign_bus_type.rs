// R30: a parameter typed `&mut Bus` must be Ranvier's Bus. The role is chosen
// by the type's name, so a different type named `Bus` is rejected by the
// compiler at the generated binding (M426 U16).
use ranvier_core::outcome::Outcome;
use ranvier_macros::transition;

struct Bus;

#[transition]
async fn invalid(_input: (), _bus: &mut Bus) -> Outcome<(), String> {
    Outcome::next(())
}

fn main() {}
