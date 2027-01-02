//! 搜索吞吐量。数据表的加载在计时之外；筛选条件几乎不命中，计的是算帧的时间，不含收集结果。

mod support;

use std::{hint::black_box, time::Instant};

use support::{
    setups::setup_of,
    vectors::{scenarios, state_of},
};
use swsh_rng::{
    filter::Filter,
    generate::{Generator, Shiny},
    search::search,
};

#[test]
#[ignore = "搜索吞吐量，使用 release 单独运行"]
fn bench_search_throughput() {
    let scenarios = scenarios();
    let cases = scenarios["overworld"].as_array().unwrap();
    let filter = Filter {
        shiny: vec![Shiny::Square],
        rare_ec: true,
        ..Filter::default()
    };
    let all_threads = rayon::current_num_threads();
    println!(
        "{:16} {:>4} {:>12} {:>10}",
        "场景", "线程", "帧", "百万帧/秒"
    );
    // 四类里取入场步骤最全的样例，是取数偏多的情形；最后一个是没有入场步骤的明雷。
    let names = [
        "sample-static",
        "sample-symbol",
        "sample-hidden",
        "fishing-items-boosted",
        "sample-aura",
    ];
    for name in names {
        let case = cases.iter().find(|case| case["name"] == name).unwrap();
        let generator = Generator::new(&setup_of(case)).unwrap();
        let origin = state_of(case);
        for threads in [1, all_threads] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
            let pool = pool.build().unwrap();
            let frames = 2_000_000 * threads as u64;
            let mut seconds: Vec<_> = (0..5)
                .map(|_| {
                    let started = Instant::now();
                    let output = pool.install(|| {
                        search(
                            &generator,
                            &filter,
                            black_box(origin),
                            0..=frames - 1,
                            100_000,
                            &|| false,
                            &|_| (),
                        )
                    });
                    assert!(!black_box(output).truncated);
                    started.elapsed().as_secs_f64()
                })
                .collect();
            seconds.sort_by(f64::total_cmp);
            let rate = frames as f64 / seconds[2] / 1e6;
            println!("{name:16} {threads:>4} {frames:>12} {rate:>10.1}");
        }
    }
}
