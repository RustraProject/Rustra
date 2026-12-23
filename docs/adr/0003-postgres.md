# 0003. Keep the PostgreSQL boundary explicit

Place connection policy, migration execution, error mapping and transaction orchestration in rustra-sqlx. Shared data and repository responsibilities have no standalone package until a second adapter requires one. The optional ORM uses compile-time method generation. Dynamic SQL accepts bound values and an enumerated set of sort columns. Multi-database transactions are outside this local transaction protocol.

Use [SQLx transactions](https://docs.rs/sqlx/0.8.6/sqlx/struct.Transaction.html) for rollback on cancellation and native savepoints. A caller passes the active connection explicitly, which prevents a nested request or concurrent task silently reusing another unit of work. The independent propagation mode has a finite acquisition budget.
