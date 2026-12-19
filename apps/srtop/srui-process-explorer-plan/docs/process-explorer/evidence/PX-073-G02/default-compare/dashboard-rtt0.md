SRUI session over real SSH through the TCP relay, RTT added by the relay (RTT/2 each way); 3 runs per RTT; steady window 10 s after 1 s. min / median / p95 / max.

| RTT ms | Rows | Attach ms (ssh start to snapshot applied) | Startup payload B | Startup encrypted B | Payload down B/s | Encrypted down B/s | App transactions in window |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 342 / 342 / 343 / 343 | 722.7 / 750.3 / 1029.0 / 1029.0 | 61683 / 66974 / 68686 / 68686 | 69519 / 74827 / 76359 / 76359 | 4052 / 4258 / 4496 / 4496 | 4126 / 4317 / 4565 / 4565 | 37 / 37 / 39 / 39 |
