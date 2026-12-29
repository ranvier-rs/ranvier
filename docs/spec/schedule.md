# Schedules

| Rule | |
|---|---|
| SCH-001 | Every time of a schedule is one execution, however many runners have it and whenever one of them dies. Its id is made of the name and the time, its input from the time, and its caller is the schedule, in the tenant this names. |
| SCH-002 | While the execution of the time before has not ended, nothing starts, and that is counted. A schedule can say that another one starts beside it. |
| SCH-003 | If nobody could start it in time, the last of the missed times is made up for once, with that time. A schedule can say that none is that was more than a minute ago. |
| SCH-004 | Fixed hours and minutes are those of a time zone, and come once a day also where the clocks change: right after a time that does not exist, and at the first one of two. Other schedules follow the time that passes. |
| SCH-005 | A schedule has one rule at a time. If another version of the application has another one, that of the store holds until no living runner has it, and then the other one goes on from there. Going back to an older version is no different. |
| SCH-006 | In a store that takes nothing new no time passes for a schedule. Once it is open again, this is as if nobody had been there. |
| SCH-007 | Somebody who may decide for all tenants can hold a schedule. When that has returned, it starts nothing until it is released, and goes on then with the next time from that moment. |
| SCH-008 | A schedule that no living runner has starts nothing. It is listed as such, and can be deleted; one that a runner has cannot. Its executions stay. |
