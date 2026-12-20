SRUI session over real SSH through the TCP relay, RTT added by the relay (RTT/2 each way); 3 runs per RTT; steady window 10 s after 1 s. min / median / p95 / max.

| RTT ms | Rows | Attach ms (ssh start to snapshot applied) | Startup payload B | Startup encrypted B | Payload down B/s | Encrypted down B/s | App transactions in window |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 340 / 343 / 343 / 343 | 700.9 / 851.2 / 1037.3 / 1037.3 | 45350 / 45820 / 45839 / 45839 | 53067 / 53491 / 53575 / 53575 | 4018 / 4106 / 4844 / 4844 | 4079 / 4156 / 4917 / 4917 | 28 / 30 / 30 / 30 |
