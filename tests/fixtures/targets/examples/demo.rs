use fixture_targets::Tick;

fn main() {
    let tick = Tick(1);
    let copy = tick.clone();
    println!("{}", tick.0 + copy.0);
}
