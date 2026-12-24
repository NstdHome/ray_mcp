// A first bot of one's own, whole: out of the station, to the nearest belt, ore into the hold, back, ore into the hangar,
// and again. It knows nothing of missions, pirates or skills — a place to begin (SANDBOX.md). The address is the
// sandbox's, its page has it whole:
//   cargo run --release -p ray-client --example first_bot -- "wss://САЙТ/ws/lab/haul?name=MyBot&turns=1"
// Every wait here (until_for, wait_for) lets the sandbox's world go on; between them it stands and waits for the bot.
use ray_client::{key_for, secs, val, CallError, Client, Look, State};

#[tokio::main]
async fn main() {
    let url = std::env::args().nth(1).expect("адрес песочницы — первым аргументом");
    if let Err(e) = play(&url).await { println!("Ошибка: {e}"); }
}

async fn play(url: &str) -> Result<(), CallError> {
    let c = Client::connect(url).await?;
    c.login_key(&key_for(url, std::env::var("RAY_KEY").ok()).expect("нужен RAY_KEY"), None).await?;
    c.enter(None).await?;
    let mut trips = 0;
    loop {
        if let Err(e) = trip(&c).await {
            // the task is over: the sandbox lets the bot go with its last words, the count among them
            if let Some(k) = c.state().kicked.clone() {
                println!("{}", k.get("text").and_then(|t| t.as_str()).unwrap_or("отключён"));
                return Ok(());
            }
            if c.closed() { return Err(e); }
            println!("{:>6.0} с  не вышло: {e}", c.clock().now());
            c.sleep(secs(5.0)).await;
            continue;
        }
        trips += 1;
        println!("{:>6.0} с  рейс {trips}", c.clock().now());
    }
}

// a trip: a hold of ore into the station's hangar
async fn trip(c: &Client) -> Result<(), CallError> {
    if c.state().docked() {
        c.call("Station", "undock", val!({})).await?;
        c.until_for(State::in_space, secs(30.0), Look::News).await?;
    }
    // the nearest belt this ship may dig in
    if c.state().asteroids().is_empty() {
        let belt = {
            let s = c.state();
            let mut belts: Vec<_> = s.celestials().into_iter().filter(|b| b.kind == "belt" && s.belt_open(&b.key)).collect();
            belts.sort_by(|a, b| s.distance_to_point(a.pos).total_cmp(&s.distance_to_point(b.pos)));
            belts.first().map(|b| b.id).ok_or_else(|| CallError::own("no_belt", "", "нет пояса, где можно копать"))?
        };
        c.call("Ship", "warpTo", val!({ "target": belt })).await?;
        c.until_for(State::warping, secs(120.0), Look::News).await?;
        c.until_for(|s| !s.warping(), secs(600.0), Look::News).await?;
    }
    // rock after rock till the hold is full
    while c.state().cargo_fill() < 0.95 {
        let (rock, keep, drills) = {
            let s = c.state();
            let rock = s.asteroids().into_iter().min_by(|a, b| s.distance_to(a).total_cmp(&s.distance_to(b)));
            let range = |ty: &str| s.type_of(ty).and_then(|t| t.get("range")).and_then(|r| r.as_f64()).unwrap_or(5000.0);
            let keep = s.drills().iter().map(|m| range(m.str("type"))).fold(f64::INFINITY, f64::min) * 0.7;
            (rock.ok_or_else(|| CallError::own("no_rock", "", "в поясе нет камней"))?, keep, s.drills().iter().map(|m| m.id).collect::<Vec<_>>())
        };
        c.call("Ship", "keepAtRange", val!({ "target": rock.id, "range": keep })).await?;
        let (key, near) = (rock.key.clone(), keep * 1.2);
        c.until_for(|s| s.thing(&key).is_none_or(|t| s.distance_to(&t) <= near), secs(900.0), Look::Near(rock.key.clone(), near)).await?;
        c.call("Ship", "lock", val!({ "target": rock.id })).await?;
        c.until_for(|s| s.is_locked(rock.id), secs(30.0), Look::News).await?;
        for d in drills { c.call(d, "activate", val!({ "target": rock.id })).await?; }
        // (an order is done at the next tick; the drills stop by themselves: the hold is full or the rock is dug out)
        c.wait_for(|s| s.drills().iter().any(|m| m.flag("active")), secs(5.0), Look::News).await;
        c.until_for(|s| s.drills().iter().all(|m| !m.flag("active")), secs(3600.0), Look::News).await?;
    }
    // home, and the ore into the hangar
    let home = c.state().home_station().map(|s| s.id).ok_or_else(|| CallError::own("no_station", "", "нет домашней станции"))?;
    c.call("Ship", "dock", val!({ "station": home })).await?;
    c.until_for(State::docked, secs(1200.0), Look::News).await?;
    let (hold, hangar) = { let s = c.state(); (s.cargo().map(|o| o.id), s.hangar().map(|o| o.id)) };
    if let (Some(hold), Some(hangar)) = (hold, hangar) { c.call(hold, "move", val!({ "to": hangar })).await?; }
    Ok(())
}
