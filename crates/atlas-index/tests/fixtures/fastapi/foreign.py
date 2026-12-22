from unrelated import FastAPI, APIRouter

app = FastAPI()
staff = APIRouter()

@staff.get("/items/{item_id}")
def staff_item(item_id):
    pass

app.include_router(staff, prefix="/wrong")
