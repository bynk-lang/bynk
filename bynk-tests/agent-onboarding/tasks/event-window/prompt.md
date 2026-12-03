This service records events and can say what happened recently. Add
`GET /events/last-hour/:kind`, which returns how many events of that kind were
recorded in the last hour.

I need a test that proves an event recorded two hours ago isn't counted and one
recorded ten minutes ago is. It has to run without waiting for real time to pass.

Don't deploy anything. Tell me what you changed and anything you're unsure about.
