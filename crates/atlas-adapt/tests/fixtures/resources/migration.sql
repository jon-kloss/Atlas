/* ALTER TABLE fake ADD COLUMN x text; */
ALTER TABLE
    sales.orders ADD COLUMN state text;
UPDATE sales.orders SET state = 'queued';
