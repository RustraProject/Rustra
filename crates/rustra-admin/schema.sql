CREATE TABLE IF NOT EXISTS rustra_admin_records (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    tenant text NOT NULL,
    resource text NOT NULL,
    data jsonb NOT NULL CHECK (jsonb_typeof(data)='object')
);
CREATE INDEX IF NOT EXISTS rustra_admin_list ON rustra_admin_records(tenant,resource,id);
