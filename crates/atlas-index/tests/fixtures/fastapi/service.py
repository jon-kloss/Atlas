from fastapi import FastAPI, APIRouter as Router

app = FastAPI()
staff = Router(prefix="/staff")
guests = Router()

@staff.get("/items/{item_id}", summary="Staff view")
async def staff_item(item_id):
    pass

@guests.get(path="/items/{item_id}")
def guest_item(item_id):
    pass

app.include_router(staff, prefix="/v1")
app.include_router(guests, prefix="/public")

@app.post("/refresh")
def refresh():
    pass
