/* CREATE TABLE fake (id int);
   /* nested comment */ DROP TABLE hidden;
*/
SELECT 'FROM ghost; INSERT INTO fake VALUES (0);';
DO $trigger$ BEGIN
    UPDATE hidden SET secret = 0;
END; $trigger$;
INSERT INTO ${tenant}.orders VALUES (0);
DELETE FROM scheme://example:placeholder@invalid;
CREATE TABLE;
SELECT * FROM (SELECT 1) subquery;
SELECT * FROM generate_series(1, 5);
SELECT * FROM source /* comment */ (true);
SELECT * FROM sales . orders;
INSERT INTO sales /* comment */ . orders VALUES (1);
-- UPDATE fake SET n = 1;
