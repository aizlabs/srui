| Run | Added RTT ms | Baseline RTT ms | Profile | Interval | Window | Cap | Criteria passed | Failed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| e1e4-metrics-0-r1 | 0 | 88.0 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-0-r2 | 0 | 100.6 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-0-r3 | 0 | 38.9 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-100-128k | 100 | 30.8 | metrics | 1000 ms | wide | 128 KiB/s | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-100-r1 | 100 | 47.5 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-100-r2 | 100 | 39.2 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-100-r3 | 100 | 39.9 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-300-r1 | 300 | 38.1 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-300-r2 | 300 | 43.3 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-300-r3 | 300 | 32.9 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-600-r1 | 600 | 35.7 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-600-r2 | 600 | 44.7 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e1e4-metrics-600-r3 | 600 | 31.8 | metrics | 1000 ms | wide | - | 10 of 11 | E4b E4 short cut |
| e2e3-metrics-0-r2 | 0 | 34.6 | metrics | 1000 ms | wide | - | 9 of 10 | E2d |
| e2e3-metrics-0-r3 | 0 | 36.3 | metrics | 1000 ms | wide | - | 9 of 10 | E2d |
| full-fallback-0 | 0 | 32.8 | fallback | 1000 ms | wide | - | 19 of 21 | E2d, E4b E4 short cut |
| full-fallback-300 | 300 | 43.4 | fallback | 1000 ms | wide | - | 19 of 21 | E2d, E4b E4 short cut |
| full-metrics-0-2s | 0 | 41.4 | metrics | 2000 ms | wide | - | 19 of 21 | E2d, E4b E4 short cut |
| full-metrics-0-long | 0 | 47.4 | metrics | 1000 ms | wide | - | 21 of 24 | E2d, E4b E4 short cut, E4b E4 long cut |
| full-metrics-100-compact | 100 | 32.8 | metrics | 1000 ms | compact | - | 19 of 21 | E2d, E4b E4 short cut |

| Criterion | Runs | Passed | Failed in |
| --- | --- | --- | --- |
| E1a | 18 | 18 | - |
| E1b | 18 | 18 | - |
| E1c | 18 | 18 | - |
| E1d | 18 | 18 | - |
| E1e | 18 | 18 | - |
| E2a | 7 | 7 | - |
| E2b | 7 | 7 | - |
| E2c | 7 | 7 | - |
| E2d | 7 | 0 | e2e3-metrics-0-r2, e2e3-metrics-0-r3, full-fallback-0, full-fallback-300, full-metrics-0-2s, full-metrics-0-long, full-metrics-100-compact |
| E2e | 7 | 7 | - |
| E3a | 7 | 7 | - |
| E3b | 7 | 7 | - |
| E3c | 7 | 7 | - |
| E3d | 7 | 7 | - |
| E3e | 7 | 7 | - |
| E4a | 19 | 19 | - |
| E4b | 19 | 0 | e1e4-metrics-0-r1, e1e4-metrics-0-r2, e1e4-metrics-0-r3, e1e4-metrics-100-128k, e1e4-metrics-100-r1, e1e4-metrics-100-r2, e1e4-metrics-100-r3, e1e4-metrics-300-r1, e1e4-metrics-300-r2, e1e4-metrics-300-r3, e1e4-metrics-600-r1, e1e4-metrics-600-r2, e1e4-metrics-600-r3, full-fallback-0, full-fallback-300, full-metrics-0-2s, full-metrics-0-long, full-metrics-100-compact |
| E4c-long | 1 | 1 | - |
| E4c-short | 18 | 18 | - |
| E4d | 18 | 18 | - |
| E4e | 18 | 18 | - |
| E4f | 18 | 18 | - |

| Condition | Runs | Effective RTT ms | E1a first row s | E1e inspector ms (limit) | E1d local max ms | local median ms | remote filter result ms (median) | E4a stale ms | E4c resume s (limit) | E4c resync s | E4f replace s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| fallback 1000 ms wide, +0 ms | 1 | 33 / 33 / 33 | 1.06 / 1.06 / 1.06 | 68 / 68 / 68 (1283 / 1283 / 1283) | 2.23 / 2.23 / 2.23 | 0.61 / 0.61 / 0.61 | 78 / 78 / 78 | 75 / 75 / 75 | 1.85 / 1.85 / 1.85 (3.39 / 3.39 / 3.39) | - | 1.18 / 1.18 / 1.18 |
| fallback 1000 ms wide, +300 ms | 1 | 343 / 343 / 343 | 2.11 / 2.11 / 2.11 | 436 / 436 / 436 (1593 / 1593 / 1593) | 3.51 / 3.51 / 3.51 | 1.49 / 1.49 / 1.49 | 376 / 376 / 376 | 76 / 76 / 76 | 4.66 / 4.66 / 4.66 (7.12 / 7.12 / 7.12) | - | 4.53 / 4.53 / 4.53 |
| metrics 1000 ms compact, +100 ms | 1 | 133 / 133 / 133 | 1.55 / 1.55 / 1.55 | 171 / 171 / 171 (1383 / 1383 / 1383) | 8.78 / 8.78 / 8.78 | 0.58 / 0.58 / 0.58 | 188 / 188 / 188 | 78 / 78 / 78 | 2.59 / 2.59 / 2.59 (4.59 / 4.59 / 4.59) | - | 2.32 / 2.32 / 2.32 |
| metrics 1000 ms wide cap 128 KiB/s, +100 ms | 1 | 131 / 131 / 131 | 1.68 / 1.68 / 1.68 | 190 / 190 / 190 (1381 / 1381 / 1381) | 4.65 / 4.65 / 4.65 | 0.62 / 0.62 / 0.62 | 181 / 181 / 181 | 78 / 78 / 78 | 2.42 / 2.42 / 2.42 (4.57 / 4.57 / 4.57) | - | 2.37 / 2.37 / 2.37 |
| metrics 1000 ms wide, +0 ms | 6 | 35 / 43 / 101 | 1.46 / 1.82 / 1.99 | 95 / 116 / 209 (1289 / 1318 / 1351) | 3.91 / 5.75 / 9.29 | 0.56 / 1.29 / 1.83 | 58 / 92 / 174 | 70 / 79 / 83 | 1.46 / 1.64 / 2.08 (3.47 / 3.81 / 4.21) | 2.82 / 2.82 / 2.82 | 1.12 / 1.60 / 2.93 |
| metrics 1000 ms wide, +100 ms | 3 | 139 / 140 / 148 | 1.47 / 1.60 / 1.75 | 170 / 209 / 265 (1389 / 1390 / 1398) | 3.91 / 4.64 / 5.78 | 1.41 / 1.43 / 1.51 | 184 / 193 / 238 | 73 / 75 / 75 | 2.30 / 2.34 / 2.36 (4.67 / 4.68 / 4.77) | - | 2.02 / 2.07 / 2.19 |
| metrics 1000 ms wide, +300 ms | 3 | 333 / 338 / 343 | 1.43 / 1.59 / 2.11 | 372 / 390 / 421 (1583 / 1588 / 1593) | 3.91 / 4.93 / 5.57 | 0.62 / 0.64 / 0.70 | 364 / 379 / 387 | 75 / 77 / 86 | 4.33 / 4.46 / 4.54 (7.00 / 7.06 / 7.12) | - | 4.17 / 4.20 / 4.44 |
| metrics 1000 ms wide, +600 ms | 3 | 632 / 636 / 645 | 1.93 / 2.13 / 2.23 | 676 / 680 / 835 (1882 / 1886 / 1895) | 4.32 / 17.52 / 21.64 | 0.59 / 0.69 / 0.72 | 673 / 683 / 722 | 71 / 75 / 77 | 7.35 / 7.40 / 7.40 (10.58 / 10.63 / 10.74) | - | 7.05 / 7.08 / 7.14 |
| metrics 2000 ms wide, +0 ms | 1 | 41 / 41 / 41 | 3.93 / 3.93 / 3.93 | 60 / 60 / 60 (2291 / 2291 / 2291) | 4.07 / 4.07 / 4.07 | 0.86 / 0.86 / 0.86 | 72 / 72 / 72 | 104 / 104 / 104 | 1.83 / 1.83 / 1.83 (3.50 / 3.50 / 3.50) | - | 1.29 / 1.29 / 1.29 |

| Run | E1 window: payload / dashboard / encrypted down B/s | E3 transfers: dashboard / sections / all B/s |
| --- | --- | --- |
| e1e4-metrics-0-r1 | 3976 / 708 / 4093 | - |
| e1e4-metrics-0-r2 | 4101 / 712 / 4219 | - |
| e1e4-metrics-0-r3 | 3785 / 702 / 3902 | - |
| e1e4-metrics-100-128k | 3981 / 709 / 4094 | - |
| e1e4-metrics-100-r1 | 3936 / 690 / 4055 | - |
| e1e4-metrics-100-r2 | 4202 / 684 / 4326 | - |
| e1e4-metrics-100-r3 | 3545 / 701 / 3659 | - |
| e1e4-metrics-300-r1 | 4029 / 692 / 4147 | - |
| e1e4-metrics-300-r2 | 3973 / 700 / 4088 | - |
| e1e4-metrics-300-r3 | 3880 / 681 / 3993 | - |
| e1e4-metrics-600-r1 | 3789 / 691 / 3897 | - |
| e1e4-metrics-600-r2 | 3747 / 690 / 3856 | - |
| e1e4-metrics-600-r3 | 3924 / 691 / 4042 | - |
| e2e3-metrics-0-r2 | - | 1279 / 2900 / 5246 |
| e2e3-metrics-0-r3 | - | 1273 / 2593 / 4889 |
| full-fallback-0 | 3853 / 690 / 3972 | 1282 / 2635 / 5000 |
| full-fallback-300 | 3869 / 701 / 3984 | 1280 / 2583 / 4961 |
| full-metrics-0-2s | 2294 / 343 / 2370 | 633 / 1414 / 2538 |
| full-metrics-0-long | 3818 / 706 / 3935 | 1292 / 2576 / 4920 |
| full-metrics-100-compact | 3931 / 701 / 4042 | 1281 / 2547 / 4891 |
