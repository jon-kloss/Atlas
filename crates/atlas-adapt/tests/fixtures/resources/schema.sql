-- CREATE TABLE pretend (id int);
CREATE TABLE IF NOT EXISTS sales.orders (
    id integer primary key,
    note text default '; DROP TABLE decoy;'
);
CREATE TABLE archive.orders (id integer);
