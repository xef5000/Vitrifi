def load(db):
    return db.execute("SELECT id FROM orders")
